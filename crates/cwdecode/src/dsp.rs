//! Small DSP building blocks: oscillator, FIR decimator, moving sum.

pub use rustfft::num_complex::Complex32 as C32;
use std::f64::consts::PI;

/// Numerically controlled oscillator: multiplies by e^(-j 2π f t) to move `f` to 0 Hz.
pub struct Mixer {
    rot: (f64, f64),
    step: (f64, f64),
    n: u32,
}

impl Mixer {
    pub fn new(freq_hz: f64, rate: f64) -> Mixer {
        let mut m = Mixer { rot: (1.0, 0.0), step: (1.0, 0.0), n: 0 };
        m.set_freq(freq_hz, rate);
        m
    }
    pub fn set_freq(&mut self, freq_hz: f64, rate: f64) {
        let w = -2.0 * PI * freq_hz / rate;
        self.step = (w.cos(), w.sin());
    }
    #[inline]
    pub fn mix(&mut self, x: C32) -> C32 {
        let (c, s) = self.rot;
        let y = x * C32::new(c as f32, s as f32);
        self.rot = (c * self.step.0 - s * self.step.1, c * self.step.1 + s * self.step.0);
        self.n += 1;
        if self.n & 1023 == 0 {
            let m = (self.rot.0 * self.rot.0 + self.rot.1 * self.rot.1).sqrt();
            self.rot = (self.rot.0 / m, self.rot.1 / m);
        }
        y
    }
}

/// Windowed-sinc low-pass FIR that keeps every `factor`-th output.
pub struct Decimator {
    taps: Vec<f32>,
    hist: Vec<C32>,
    pos: usize,
    factor: usize,
    phase: usize,
}

impl Decimator {
    /// Cut-off at 0.4 of the output rate (so the band to 0.4·out is flat and aliasing
    /// from above 0.6·out is suppressed).
    pub fn new(factor: usize) -> Decimator {
        let n = 10 * factor + 1;
        let fc = 0.42 / factor as f64; // cycles per input sample
        let mid = (n - 1) as f64 / 2.0;
        let mut taps: Vec<f32> = (0..n)
            .map(|i| {
                let x = i as f64 - mid;
                let sinc = if x == 0.0 { 2.0 * fc } else { (2.0 * PI * fc * x).sin() / (PI * x) };
                // Blackman window.
                let w = 0.42 - 0.5 * (2.0 * PI * i as f64 / (n - 1) as f64).cos()
                    + 0.08 * (4.0 * PI * i as f64 / (n - 1) as f64).cos();
                (sinc * w) as f32
            })
            .collect();
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        Decimator { hist: vec![C32::default(); 2 * n], taps, pos: 0, factor, phase: 0 }
    }

    /// Push one input sample; returns an output sample every `factor` inputs.
    #[inline]
    pub fn push(&mut self, x: C32) -> Option<C32> {
        let n = self.taps.len();
        // Double-length ring so the window is always contiguous.
        self.hist[self.pos] = x;
        self.hist[self.pos + n] = x;
        self.pos = (self.pos + 1) % n;
        self.phase += 1;
        if self.phase < self.factor {
            return None;
        }
        self.phase = 0;
        let win = &self.hist[self.pos..self.pos + n];
        let mut acc = C32::default();
        for (t, s) in self.taps.iter().zip(win) {
            acc += *s * *t;
        }
        Some(acc)
    }
}

/// Split a decimation factor into stages of at most 8.
pub fn stages(mut total: u32) -> Vec<usize> {
    let mut out = Vec::new();
    while total > 1 {
        let f = (2..=8).rev().find(|f| total % f == 0).unwrap_or(total);
        out.push(f as usize);
        total /= f;
    }
    out
}

/// Moving average of complex samples over a window that can change length.
pub struct Boxcar {
    buf: Vec<C32>,
    len: usize,
    pos: usize,
    sum: C32,
    count: usize,
}

impl Boxcar {
    pub fn new(max: usize, len: usize) -> Boxcar {
        Boxcar { buf: vec![C32::default(); max], len: len.clamp(1, max), pos: 0, sum: C32::default(), count: 0 }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn set_len(&mut self, len: usize) {
        let len = len.clamp(1, self.buf.len());
        if len != self.len {
            self.len = len;
            // Rebuild the sum from the newest `len` samples.
            self.sum = C32::default();
            let m = self.buf.len();
            for k in 0..len {
                self.sum += self.buf[(self.pos + m - 1 - k) % m];
            }
        }
    }
    #[inline]
    pub fn push(&mut self, x: C32) -> C32 {
        let m = self.buf.len();
        let old = self.buf[(self.pos + m - self.len) % m];
        self.buf[self.pos] = x;
        self.pos = (self.pos + 1) % m;
        self.sum += x - old;
        self.count += 1;
        // Re-sum now and then so rounding errors don't build up.
        if self.count % 4096 == 0 {
            let l = self.len;
            self.len = 0;
            self.set_len(l);
        }
        self.sum / self.len as f32
    }
}

/// Linear-phase low-pass FIR (windowed sinc, Blackman-Harris) on complex samples.
pub struct Fir {
    taps: Vec<f32>,
    hist: Vec<C32>,
    pos: usize,
}

impl Fir {
    /// `cutoff` and `transition` as fractions of the sample rate.
    pub fn lowpass(cutoff: f64, len: usize) -> Fir {
        let n = len | 1;
        let mid = (n - 1) as f64 / 2.0;
        let mut taps: Vec<f32> = (0..n)
            .map(|i| {
                let x = i as f64 - mid;
                let sinc = if x == 0.0 { 2.0 * cutoff } else { (2.0 * PI * cutoff * x).sin() / (PI * x) };
                let r = 2.0 * PI * i as f64 / (n - 1) as f64;
                let w = 0.35875 - 0.48829 * r.cos() + 0.14128 * (2.0 * r).cos() - 0.01168 * (3.0 * r).cos();
                (sinc * w) as f32
            })
            .collect();
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        Fir { hist: vec![C32::default(); 2 * n], taps, pos: 0 }
    }

    /// Gaussian pulse: no ringing in time, sidelobe-free in frequency. `width` is the
    /// equivalent rectangular length in samples (the same noise bandwidth as a boxcar
    /// of that length).
    pub fn gaussian(width: f64) -> Fir {
        // A Gaussian with standard deviation s has the noise bandwidth of a boxcar of 2·√π·s.
        let s = width / (2.0 * std::f64::consts::PI.sqrt());
        let half = (3.0 * s).ceil() as usize;
        let mut taps: Vec<f32> =
            (0..=2 * half).map(|i| (-0.5 * ((i as f64 - half as f64) / s).powi(2)).exp() as f32).collect();
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        let n = taps.len();
        Fir { hist: vec![C32::default(); 2 * n], taps, pos: 0 }
    }

    #[inline]
    pub fn push(&mut self, x: C32) -> C32 {
        let n = self.taps.len();
        self.hist[self.pos] = x;
        self.hist[self.pos + n] = x;
        self.pos = (self.pos + 1) % n;
        let mut acc = C32::default();
        for (t, s) in self.taps.iter().zip(&self.hist[self.pos..self.pos + n]) {
            acc += *s * *t;
        }
        acc
    }
}

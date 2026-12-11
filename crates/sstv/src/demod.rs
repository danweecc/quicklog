//! Audio to "phase steps": the signal is mixed down around the middle of the SSTV band,
//! low-pass filtered, decimated to about 12 kHz, and each sample is multiplied by the
//! conjugate of the one `lag` samples before. The angle of a sum of steps over any stretch
//! of time is that stretch's mean frequency, weighted by signal strength, which keeps
//! noise from weak moments out of the estimate.
//!
//! The lag is not 1: band-limited noise is correlated from one sample to the next, which
//! would pull every estimate towards the middle of the band (by 40 Hz at 6 dB SNR). The
//! filter is cut so that the noise correlation is zero at exactly `lag` samples, which
//! removes that bias; `lag` is as long as the band (±1/(2·lag) of the rate) allows.

use std::f64::consts::PI;

/// Mixed to 0 Hz.
pub const CENTER_HZ: f32 = 1700.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C {
    pub re: f32,
    pub im: f32,
}

impl C {
    pub fn add(self, o: C) -> C {
        C { re: self.re + o.re, im: self.im + o.im }
    }
    pub fn arg(self) -> f32 {
        self.im.atan2(self.re)
    }
}

pub struct Demod {
    pub in_rate: u32,
    /// Rate of the steps, Hz.
    pub rate: f32,
    decim: usize,
    phase: f64,
    dphase: f64,
    taps: Vec<f32>,
    /// Mixed samples, newest last (twice the taps, so a window is always contiguous).
    hist_re: Vec<f32>,
    hist_im: Vec<f32>,
    pos: usize,
    count: usize,
    /// Recent filtered samples, for the lagged product.
    zs: Vec<C>,
    zpos: usize,
    pub lag: usize,
    /// When set, every filtered sample is also pushed here (one per step, same index).
    pub z_out: Option<Vec<C>>,
}

impl Demod {
    pub fn new(in_rate: u32) -> Demod {
        let decim = (in_rate as usize / 11000).max(1);
        let fs = in_rate as f64;
        let out_rate = fs / decim as f64;
        // Pass about ±1200 Hz (1700 ± 1200 covers 500..2900 Hz).
        let lag = ((out_rate / 2400.0).round() as usize).max(1);
        let n = ((3.3 * fs / 500.0) as usize) | 1;
        let design = |cutoff_hz: f64| -> Vec<f64> {
            let c = cutoff_hz / fs;
            let mid = (n / 2) as f64;
            let t: Vec<f64> = (0..n)
                .map(|i| {
                    let x = i as f64 - mid;
                    let sinc = if x == 0.0 { 2.0 * c } else { (2.0 * PI * c * x).sin() / (PI * x) };
                    sinc * (0.54 - 0.46 * (2.0 * PI * i as f64 / (n - 1) as f64).cos())
                })
                .collect();
            let s: f64 = t.iter().sum();
            t.into_iter().map(|v| v / s).collect()
        };
        // Noise correlation at the lag = autocorrelation of the taps there; find the cutoff
        // that makes it zero (it falls as the cutoff rises through out_rate / (2 lag)).
        let corr = |h: &[f64]| -> f64 { (0..n - lag * decim).map(|i| h[i] * h[i + lag * decim]).sum() };
        let nominal = out_rate / (2.0 * lag as f64);
        let (mut lo, mut hi) = (nominal * 0.7, nominal * 1.3);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if corr(&design(mid)) > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let taps: Vec<f32> = design(0.5 * (lo + hi)).into_iter().map(|v| v as f32).collect();
        Demod {
            in_rate,
            rate: in_rate as f32 / decim as f32,
            decim,
            phase: 0.0,
            dphase: 2.0 * PI * CENTER_HZ as f64 / fs,
            hist_re: vec![0.0; 2 * n],
            hist_im: vec![0.0; 2 * n],
            taps,
            pos: 0,
            count: 0,
            zs: vec![C::default(); lag],
            zpos: 0,
            lag,
            z_out: None,
        }
    }

    /// Feed audio; push one step per output sample.
    pub fn feed(&mut self, x: &[f32], out: &mut Vec<C>) {
        let n = self.taps.len();
        for &s in x {
            let (sn, cs) = self.phase.sin_cos();
            self.phase += self.dphase;
            if self.phase > PI {
                self.phase -= 2.0 * PI;
            }
            let re = s * cs as f32;
            let im = -s * sn as f32;
            self.hist_re[self.pos] = re;
            self.hist_re[self.pos + n] = re;
            self.hist_im[self.pos] = im;
            self.hist_im[self.pos + n] = im;
            self.pos = (self.pos + 1) % n;
            self.count += 1;
            if self.count % self.decim != 0 {
                continue;
            }
            // Oldest sample sits at `pos`.
            let (wr, wi) = (&self.hist_re[self.pos..self.pos + n], &self.hist_im[self.pos..self.pos + n]);
            let (mut zr, mut zi) = (0.0f32, 0.0f32);
            for k in 0..n {
                zr += wr[k] * self.taps[k];
                zi += wi[k] * self.taps[k];
            }
            let z = C { re: zr, im: zi };
            let l = self.zs[self.zpos];
            out.push(C { re: z.re * l.re + z.im * l.im, im: z.im * l.re - z.re * l.im });
            if let Some(zo) = &mut self.z_out {
                zo.push(z);
            }
            self.zs[self.zpos] = z;
            self.zpos = (self.zpos + 1) % self.lag;
        }
    }

    /// Radians of summed step angle to Hz: `rate / (2π lag)` is passed as `scale`.
    pub fn scale(&self) -> f32 {
        self.rate / self.lag as f32
    }

    /// Delay through the filter, in steps (the same for every tone, so it only shifts the
    /// time axis).
    pub fn delay_steps(&self) -> f32 {
        (self.taps.len() / 2) as f32 / self.decim as f32
    }
}

/// Mean frequency of a run of steps, Hz (None if there's no signal at all). `rate` is
/// [`Demod::scale`].
pub fn freq(steps: &[C], rate: f32) -> Option<f32> {
    let mut s = C::default();
    for c in steps {
        s = s.add(*c);
    }
    if s.re == 0.0 && s.im == 0.0 {
        return None;
    }
    Some(CENTER_HZ + s.arg() * rate / (2.0 * std::f32::consts::PI))
}

//! Tone energy over any stretch of the filtered signal, for finding sync pulses in noise.
//!
//! The share of the signal's power that sits on one tone over a window: 1 for a clean
//! tone, about 1/(window length) for noise. Unlike reading the frequency moment by moment,
//! it adds up every sample of the pulse coherently, so a 1200 Hz sync pulse stands out of
//! noise far below the level where the picture itself is readable.

use crate::demod::{C, CENTER_HZ};

/// Prefix sums over a stretch of filtered samples, for one tone.
pub struct ToneEnergy {
    /// Sum of z[n] e^(-jwn) and of |z[n]|^2 for n < i.
    y: Vec<(f64, f64)>,
    p: Vec<f64>,
}

impl ToneEnergy {
    /// `z`: filtered samples (mixed down by CENTER_HZ) at `rate`; `hz`: the tone, audio Hz.
    pub fn new(z: &[C], hz: f32, rate: f32) -> ToneEnergy {
        let w = -2.0 * std::f64::consts::PI * (hz - CENTER_HZ) as f64 / rate as f64;
        let mut y = Vec::with_capacity(z.len() + 1);
        let mut p = Vec::with_capacity(z.len() + 1);
        y.push((0.0, 0.0));
        p.push(0.0);
        let (mut sr, mut si, mut sp) = (0.0f64, 0.0f64, 0.0f64);
        for (n, c) in z.iter().enumerate() {
            // Recomputing the phase each sample keeps it exact over millions of samples.
            let (s, co) = (w * n as f64).sin_cos();
            let (re, im) = (c.re as f64, c.im as f64);
            sr += re * co - im * s;
            si += re * s + im * co;
            sp += re * re + im * im;
            y.push((sr, si));
            p.push(sp);
        }
        ToneEnergy { y, p }
    }

    pub fn len(&self) -> usize {
        self.p.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Share of the power in [i, i + n) that is on the tone (0..1).
    pub fn share(&self, i: usize, n: usize) -> f32 {
        let j = (i + n).min(self.len());
        if j <= i {
            return 0.0;
        }
        let (re, im) = (self.y[j].0 - self.y[i].0, self.y[j].1 - self.y[i].1);
        let pw = self.p[j] - self.p[i];
        if pw <= 0.0 {
            return 0.0;
        }
        ((re * re + im * im) / ((j - i) as f64 * pw)) as f32
    }

    /// How much a pulse of `n` samples starting at `i` looks like a sync: the tone over
    /// the pulse, less the tone over as long again after it (never the tone in a picture).
    pub fn pulse(&self, i: usize, n: usize) -> f32 {
        self.share(i, n) - self.share(i + n, n)
    }
}

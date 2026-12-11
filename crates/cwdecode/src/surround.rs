//! What the frequencies next to the signal are doing. A CW signal is narrow: it stands out
//! from the spots beside it. Noise, static crashes and wide signals are as strong there.

use crate::dsp::{Fir, Mixer, C32};
use crate::{CHANNEL_RATE, TICK_S};

/// Distance of the spots from the signal, Hz (both sides). The second quietest is used, so
/// neighbouring stations on some of them don't matter.
const OFFSETS_HZ: [f64; 6] = [-230.0, -170.0, -110.0, 110.0, 170.0, 230.0];
const WIDTH_MS: f64 = 20.0;

pub struct Surround {
    spots: Vec<(Mixer, Fir, C32)>,
    fast: f32,
    slow: f32,
}

impl Surround {
    pub fn new() -> Surround {
        let w = WIDTH_MS * CHANNEL_RATE as f64 / 1000.0;
        let spots = OFFSETS_HZ.iter().map(|&hz| (Mixer::new(hz, CHANNEL_RATE as f64), Fir::gaussian(w), C32::default())).collect();
        Surround { spots, fast: 0.0, slow: 0.0 }
    }

    /// One baseband sample (signal at 0 Hz, before any filter).
    pub fn push(&mut self, x: C32) {
        for (m, f, out) in &mut self.spots {
            *out = f.push(m.mix(x));
        }
    }

    /// Once per tick: the power beside the signal now, in a 20 ms filter. Follows a static
    /// crash at once and otherwise averages over about a second.
    pub fn tick(&mut self) -> f32 {
        let mut p = [0f32; OFFSETS_HZ.len()];
        for (a, s) in p.iter_mut().zip(&self.spots) {
            *a = s.2.norm_sqr();
        }
        p.sort_unstable_by(|a, b| a.total_cmp(b));
        // For noise the second lowest of six is on average 1/6 + 1/5 of the mean.
        let now = p[1] / (1.0 / 6.0 + 1.0 / 5.0);
        if self.slow == 0.0 {
            (self.fast, self.slow) = (now, now);
        }
        self.fast += TICK_S / 0.04 * (now - self.fast);
        self.slow += TICK_S / 1.0 * (now - self.slow);
        self.fast.max(self.slow)
    }
}

impl Default for Surround {
    fn default() -> Self {
        Self::new()
    }
}

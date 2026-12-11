//! One signal from the I/Q stream to an envelope value per tick.

use crate::dsp::{stages, Boxcar, Decimator, Fir, Mixer, C32};
use crate::{CHANNEL_RATE, TICK_S};

pub struct Channel {
    rate: u32,
    mixer: Mixer,
    decim: Vec<Decimator>,
    filter: Boxcar,
    narrow: Option<Fir>,
    tick_phase: usize,
    per_tick: usize,
    last: C32,
}

impl Channel {
    /// `rate` must be a multiple of 1 kHz. `freq_hz` is the signal's offset from the
    /// centre of the I/Q stream. `filter_ms` is the matched-filter length.
    pub fn new(rate: u32, freq_hz: f64, filter_ms: usize) -> Channel {
        assert!(rate % CHANNEL_RATE == 0, "I/Q rate must be a multiple of 1 kHz");
        Channel {
            rate,
            mixer: Mixer::new(freq_hz, rate as f64),
            decim: stages(rate / CHANNEL_RATE).into_iter().map(Decimator::new).collect(),
            filter: Boxcar::new(200, filter_ms),
            narrow: None,
            tick_phase: 0,
            per_tick: (TICK_S * CHANNEL_RATE as f32).round() as usize,
            last: C32::default(),
        }
    }

    pub fn set_freq(&mut self, freq_hz: f64) {
        self.mixer.set_freq(freq_hz, self.rate as f64);
    }

    /// Matched filter length in ms (samples at 1 kHz).
    pub fn set_filter_ms(&mut self, ms: usize) {
        self.filter.set_len(ms);
    }

    /// Add a sharp low-pass of ±`hz` (at the 1 kHz channel rate) before the matched filter,
    /// to keep neighbouring signals out.
    pub fn set_narrow(&mut self, hz: f64, len: usize) {
        self.narrow = Some(Fir::lowpass(hz / CHANNEL_RATE as f64, len));
    }

    /// Use a Gaussian matched filter (no ringing) of `ms` equivalent length instead of the
    /// boxcar.
    pub fn set_gaussian(&mut self, ms: f64) {
        self.filter.set_len(1);
        self.narrow = Some(Fir::gaussian(ms * CHANNEL_RATE as f64 / 1000.0));
    }

    pub fn filter_ms(&self) -> usize {
        self.filter.len()
    }

    /// Feed samples; calls `out` with each 1 kHz baseband sample (before any filter).
    pub fn baseband(&mut self, iq: &[C32], mut out: impl FnMut(C32)) {
        for &x in iq {
            let mut y = Some(self.mixer.mix(x));
            for d in &mut self.decim {
                y = match y {
                    Some(v) => d.push(v),
                    None => break,
                };
            }
            if let Some(v) = y {
                out(v);
            }
        }
    }

    /// Feed interleaved samples; calls `tick` with the envelope magnitude for every tick.
    pub fn process(&mut self, iq: &[C32], mut tick: impl FnMut(f32)) {
        for &x in iq {
            let mut y = Some(self.mixer.mix(x));
            for d in &mut self.decim {
                y = match y {
                    Some(v) => d.push(v),
                    None => break,
                };
            }
            if let Some(mut v) = y {
                if let Some(n) = &mut self.narrow {
                    v = n.push(v);
                }
                self.last = self.filter.push(v);
                self.tick_phase += 1;
                if self.tick_phase >= self.per_tick {
                    self.tick_phase = 0;
                    tick(self.last.norm());
                }
            }
        }
    }
}

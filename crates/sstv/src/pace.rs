//! Audio paced by the local clock: a flywheel for the sound path.
//!
//! A radio's audio stream arrives in frames. Some come late and then in a bunch (the
//! stream was delayed), which is harmless; some never come (the radio skipped them), and
//! then everything after is early by that much: a chart coming in jumps sideways, and
//! nothing in the audio itself says by how much. The local clock does: each frame's
//! lateness (when it arrived, against how much audio came before it) is steady while
//! nothing is lost, wanders up and back when the stream is delayed, and steps up for
//! good by the length of what was skipped.
//!
//! [`Pacer`] holds the audio back a few seconds, looks at the lateness on either side of
//! each frame (the least of it over a couple of seconds, so delays do not count), and puts
//! silence of the missing length in front of the frame where it stepped up. Charts and
//! pictures then keep their timing through audio the radio dropped.

use std::collections::VecDeque;

/// Audio is held this long before it is handed on.
pub const HOLD_S: f64 = 3.0;
/// Lateness is compared over this long either side of a frame.
const WINDOW_S: f64 = 2.5;
/// A step smaller than this is the stream's own jitter (or the two clocks drifting).
const MIN_GAP_S: f64 = 0.002;
/// A gap longer than this is the audio stopping, not a skip: the timing starts afresh.
const MAX_GAP_S: f64 = 10.0;

struct Frame {
    samples: Vec<f32>,
    /// Arrival, seconds (local clock).
    t: f64,
    /// Arrival against the audio before it, samples: `t * rate - samples before`.
    late: f64,
}

pub struct Pacer {
    rate: f64,
    held: VecDeque<Frame>,
    /// Recent frames handed on: (arrival, lateness).
    past: VecDeque<(f64, f64)>,
    /// Samples counted so far (received and filled in).
    count: f64,
    /// Silence put in so far, samples.
    pub filled: u64,
}

impl Pacer {
    pub fn new(rate: u32) -> Pacer {
        Pacer { rate: rate as f64, held: VecDeque::new(), past: VecDeque::new(), count: 0.0, filled: 0 }
    }

    /// A frame arrived at `t` seconds. Returns the audio now due (silence included where
    /// the radio skipped some), and the gaps filled, in samples.
    pub fn push(&mut self, samples: Vec<f32>, t: f64) -> (Vec<f32>, Vec<usize>) {
        let late = t * self.rate - self.count;
        self.count += samples.len() as f64;
        self.held.push_back(Frame { samples, t, late });
        let mut out = Vec::new();
        let mut gaps = Vec::new();
        while self.held.front().is_some_and(|f| f.t < t - HOLD_S) {
            let f = self.held.pop_front().unwrap();
            let t0 = f.t;
            out.extend_from_slice(&f.samples);
            self.past.push_back((t0, f.late));
            while self.past.front().is_some_and(|p| p.0 < t0 - WINDOW_S) {
                self.past.pop_front();
            }
            // Was audio skipped right after this frame? The least lateness up to here
            // against the least after it.
            let before = self.past.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
            let after = self.held.iter().take_while(|g| g.t <= t0 + WINDOW_S).map(|g| g.late).fold(f64::INFINITY, f64::min);
            let step = after - before;
            if after.is_finite() && step > MIN_GAP_S * self.rate {
                if step < MAX_GAP_S * self.rate {
                    let n = step.round() as usize;
                    out.extend(std::iter::repeat_n(0.0, n));
                    gaps.push(n);
                    self.filled += n as u64;
                    self.count += n as f64;
                    for g in self.held.iter_mut() {
                        g.late -= n as f64;
                    }
                } else {
                    // The audio stopped for a while: start again from here.
                    self.past.clear();
                }
            }
        }
        (out, gaps)
    }

    /// Everything still held (the audio stopped).
    pub fn flush(&mut self) -> Vec<f32> {
        self.past.clear();
        self.held.drain(..).flat_map(|f| f.samples).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 48 kHz in frames of 1024 with arrival jitter; `skip` frames never arrive, and
    /// `delay` holds the stream back for a while (then it comes all at once). Returns the
    /// audio handed on (each sample its index in the original stream, or -1 for filled
    /// silence) and the gaps.
    fn run(frames: usize, skip: &[usize], delay: Option<(usize, f64)>) -> (Vec<f32>, Vec<usize>) {
        run_ppm(frames, skip, delay, 0.0)
    }

    fn run_ppm(frames: usize, skip: &[usize], delay: Option<(usize, f64)>, ppm: f64) -> (Vec<f32>, Vec<usize>) {
        let rate = 48000;
        let mut p = Pacer::new(rate);
        let mut out = Vec::new();
        let mut gaps = Vec::new();
        let mut seed = 7u64;
        let mut stall_until = 0.0;
        for k in 0..frames {
            let due = (k + 1) as f64 * 1024.0 / rate as f64 * (1.0 + ppm * 1e-6);
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let jitter = 0.004 * ((seed >> 11) as f64 / (1u64 << 53) as f64);
            if let Some((at, len)) = delay {
                if k == at {
                    stall_until = due + len;
                }
            }
            let t = (due + jitter).max(stall_until);
            if skip.contains(&k) {
                continue;
            }
            let samples: Vec<f32> = (0..1024).map(|i| (k * 1024 + i) as f32).collect();
            let (o, g) = p.push(samples, t);
            out.extend(o.iter().map(|&v| if v == 0.0 { -1.0 } else { v }));
            gaps.extend(g);
        }
        (out, gaps)
    }

    /// Handed-on samples that are not where they belong.
    fn misplaced(out: &[f32]) -> usize {
        out.iter().enumerate().filter(|&(i, &v)| v >= 0.0 && v as usize != i).count()
    }

    #[test]
    fn steady_stream_passes_untouched() {
        let (out, gaps) = run(3000, &[], None);
        assert!(gaps.is_empty(), "{gaps:?}");
        assert_eq!(misplaced(&out), 0);
    }

    #[test]
    fn skipped_audio_is_filled_where_it_was() {
        let (out, gaps) = run(3000, &[700, 1500, 1501], None);
        // A frame that came late by chance right before a skip can take a little of the
        // gap in front of it (by its lateness, a few milliseconds at most).
        let total: usize = gaps.iter().sum();
        assert!(total.abs_diff(3072) <= 200 && gaps.len() <= 4, "{gaps:?}");
        // Everything after is back in place, to the gap's rounding.
        let off: Vec<i64> = out.iter().enumerate().filter(|&(_, &v)| v >= 0.0).map(|(i, &v)| i as i64 - v as i64).collect();
        assert!(off[off.len() - 1].abs() <= 200, "{}", off[off.len() - 1]);
    }

    #[test]
    fn radio_clock_off_is_not_a_gap() {
        for ppm in [-300.0, 300.0] {
            let (out, gaps) = run_ppm(6000, &[], None, ppm);
            assert!(gaps.is_empty(), "{ppm} ppm: {gaps:?}");
            assert_eq!(misplaced(&out), 0);
        }
    }

    #[test]
    fn delayed_audio_is_not_a_gap() {
        let (out, gaps) = run(3000, &[], Some((1000, 1.2)));
        assert!(gaps.is_empty(), "{gaps:?}");
        assert_eq!(misplaced(&out), 0);
    }
}

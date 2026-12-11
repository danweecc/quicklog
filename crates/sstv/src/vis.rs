//! VIS header detector, built for weak signals.
//!
//! The header is 910 ms long: two 300 ms leaders at 1900 Hz (with a 10 ms break at 1200),
//! a 30 ms start bit at 1200, seven data bits and a parity bit (30 ms each, 1100 = 1,
//! 1300 = 0, least significant first) and a 30 ms stop bit at 1200. For every millisecond
//! the detector asks "did a header just end here?":
//!
//! 1. The leaders, 600 ms of one steady tone, are found from the summed phase steps
//!    ([`crate::demod`]): their sum points one way when a tone is there and averages out in
//!    noise. The mistuning (up to ±250 Hz) is measured from the phase turn between
//!    millisecond sums of the signal mixed down from 1900 Hz, which unlike the phase steps
//!    is not pulled towards the band centre by noise.
//! 2. Each bit is then judged as frequency-shift keying should be: the energy at 1100 and
//!    at 1300 Hz (shifted by the mistuning) over the bit, from the filtered signal itself,
//!    with the start and stop bits checked at 1200 Hz the same way.
//! 3. A header needs the leader, a valid code with even parity and the 1200 Hz start and
//!    stop bits; among the timings that pass, the one that fits best is reported.
//!
//! Integrating whole leaders and whole bits this way finds headers well below 0 dB SNR,
//! where judging the frequency millisecond by millisecond fails.

use crate::demod::{C, CENTER_HZ};
use std::collections::VecDeque;

/// Millisecond bins kept: the whole header.
const SPAN: usize = 912;
/// A header is reported this long after its end, ms, if no better timing turned up.
const REPORT_MS: u64 = 150;
/// Largest mistuning accepted, Hz.
pub const MAX_OFFSET: f32 = 250.0;
/// Leader steadiness needed before the bits are looked at (noise alone: about 0.05).
const MIN_LEADER: f32 = 0.16;
/// Tone contrast over the start, stop and data bits needed (noise alone: about 0.2, at
/// best 0.5).
const MIN_BITS: f32 = 0.62;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vis {
    pub code: u8,
    /// Leader frequency minus 1900, Hz.
    pub offset_hz: f32,
    /// End of the stop bit, absolute ms bin (coarse; refined on the steps).
    pub end_ms: u64,
    /// How well it fits, higher is better (up to 2): `leader + bits`.
    pub score: f32,
    /// Leader steadiness (0..1) and bit tone contrast (0..1).
    pub leader: f32,
    pub bits: f32,
}

pub struct VisDetector {
    rate: f32,
    bins: VecDeque<C>,
    /// |bin| of each bin, for normalising.
    mags: VecDeque<f32>,
    /// Filtered samples (one per step) covering the bins.
    z: VecDeque<C>,
    /// Absolute index of the next bin.
    next_bin: u64,
    acc: C,
    acc_mag: f32,
    /// The filtered signal mixed down from 1900 Hz, summed over each bin.
    mix: VecDeque<C>,
    acc_mix: (f64, f64),
    /// Running phasor for the mix.
    ph: (f64, f64),
    dph: (f64, f64),
    /// Absolute step index fed so far.
    steps: u64,
    best: Option<Vis>,
    /// No new header before this bin.
    holdoff: u64,
    /// Thresholds (see MIN_LEADER, MIN_BITS); public for measuring.
    pub min_leader: f32,
    pub min_bits: f32,
}

impl VisDetector {
    /// `rate`: steps per second; `_scale`: [`crate::demod::Demod::scale`] (unused now the
    /// mistuning comes from the mixed bins).
    pub fn new(rate: f32, _scale: f32) -> VisDetector {
        VisDetector {
            rate,
            bins: VecDeque::with_capacity(SPAN + 1),
            mags: VecDeque::with_capacity(SPAN + 1),
            z: VecDeque::new(),
            next_bin: 0,
            acc: C::default(),
            acc_mag: 0.0,
            mix: VecDeque::with_capacity(SPAN + 1),
            acc_mix: (0.0, 0.0),
            ph: (1.0, 0.0),
            dph: {
                let w = -2.0 * std::f64::consts::PI * (1900.0 - CENTER_HZ) as f64 / rate as f64;
                (w.cos(), w.sin())
            },
            steps: 0,
            best: None,
            holdoff: 0,
            min_leader: MIN_LEADER,
            min_bits: MIN_BITS,
        }
    }

    /// Absolute step index where bin `b` starts.
    pub fn bin_start(&self, b: u64) -> u64 {
        (b as f64 * self.rate as f64 / 1000.0).round() as u64
    }

    /// Feed steps and the filtered samples they came from (same length); returns a header
    /// once it is complete and the best timing is known.
    pub fn feed(&mut self, steps: &[C], z: &[C]) -> Option<Vis> {
        let mut found = None;
        for (i, &s) in steps.iter().enumerate() {
            self.acc = self.acc.add(s);
            self.acc_mag += (s.re * s.re + s.im * s.im).sqrt();
            let zi = z.get(i).copied().unwrap_or_default();
            self.z.push_back(zi);
            let (pr, pi) = self.ph;
            self.acc_mix.0 += zi.re as f64 * pr - zi.im as f64 * pi;
            self.acc_mix.1 += zi.re as f64 * pi + zi.im as f64 * pr;
            let (dr, di) = self.dph;
            self.ph = (pr * dr - pi * di, pr * di + pi * dr);
            self.steps += 1;
            if self.steps >= self.bin_start(self.next_bin + 1) {
                self.bins.push_back(self.acc);
                self.mags.push_back(self.acc_mag);
                self.mix.push_back(C { re: self.acc_mix.0 as f32, im: self.acc_mix.1 as f32 });
                self.acc_mix = (0.0, 0.0);
                let n = (self.ph.0 * self.ph.0 + self.ph.1 * self.ph.1).sqrt();
                self.ph = (self.ph.0 / n, self.ph.1 / n);
                self.acc = C::default();
                self.acc_mag = 0.0;
                self.next_bin += 1;
                if self.bins.len() > SPAN {
                    self.bins.pop_front();
                    self.mags.pop_front();
                    self.mix.pop_front();
                }
                let keep = (self.steps - self.bin_start(self.next_bin.saturating_sub(self.bins.len() as u64))) as usize;
                while self.z.len() > keep {
                    self.z.pop_front();
                }
                if let Some(v) = self.check() {
                    found = Some(v);
                }
            }
        }
        found
    }

    /// Sum of the bins from `from_ms` before the newest edge up to `to_ms` before it, and
    /// the sum of their magnitudes.
    fn sum(&self, from_ms: usize, to_ms: usize) -> (C, f32) {
        let n = self.bins.len();
        let mut s = C::default();
        let mut m = 0.0;
        for i in (n - from_ms)..(n - to_ms) {
            s = s.add(self.bins[i]);
            m += self.mags[i];
        }
        (s, m)
    }

    /// Leader frequency minus 1900 from the mixed bins between `from_ms` and `to_ms`
    /// before the newest edge: the phase turn from bin to bin. Unlike the phase steps
    /// (taken a few samples apart) this has no pull towards the band centre in noise,
    /// since noise in neighbouring bins is unrelated.
    fn mix_turn(&self, from_ms: usize, to_ms: usize) -> C {
        let n = self.mix.len();
        let mut s = C::default();
        for i in (n - from_ms + 1)..(n - to_ms) {
            let (a, b) = (self.mix[i], self.mix[i - 1]);
            s = s.add(C { re: a.re * b.re + a.im * b.im, im: a.im * b.re - a.re * b.im });
        }
        s
    }

    /// Energy at `hz` over the samples from `from_ms` before the newest edge to `to_ms`
    /// before it.
    fn energy(&self, hz: f32, from_ms: usize, to_ms: usize) -> f32 {
        let end = self.steps;
        let ms = |t: usize| (t as f64 * self.rate as f64 / 1000.0).round() as u64;
        let first = end - self.z.len() as u64;
        let (a, b) = (end.saturating_sub(ms(from_ms)).max(first), end.saturating_sub(ms(to_ms)));
        if b <= a {
            return 0.0;
        }
        let w = -2.0 * std::f64::consts::PI * (hz - CENTER_HZ) as f64 / self.rate as f64;
        let (dr, di) = (w.cos(), w.sin());
        let (mut pr, mut pi) = (1.0f64, 0.0f64);
        let (mut sr, mut si) = (0.0f64, 0.0f64);
        for k in (a - first) as usize..(b - first) as usize {
            let z = self.z[k];
            sr += z.re as f64 * pr - z.im as f64 * pi;
            si += z.re as f64 * pi + z.im as f64 * pr;
            (pr, pi) = (pr * dr - pi * di, pr * di + pi * dr);
        }
        ((sr * sr + si * si) / (b - a) as f64) as f32
    }

    fn check(&mut self) -> Option<Vis> {
        let m = self.next_bin;
        let cand = if self.bins.len() >= SPAN - 2 && m >= self.holdoff { self.evaluate(m) } else { None };
        if let Some(c) = cand {
            if self.best.is_none_or(|b| c.score > b.score) {
                self.best = Some(c);
            }
        }
        // Report once nothing better turned up for REPORT_MS (timings a few bits early can
        // pass too, with lower scores).
        if let Some(b) = self.best {
            if m >= b.end_ms + REPORT_MS {
                self.best = None;
                self.holdoff = m + 500;
                return Some(b);
            }
        }
        None
    }

    fn evaluate(&self, m: u64) -> Option<Vis> {
        // Leaders: 910..610 and 600..300 ms before the end (a few ms in from each edge).
        let (l1, m1) = self.sum(905, 615);
        let (l2, m2) = self.sum(595, 305);
        let lead = l1.add(l2);
        let mags = m1 + m2;
        if mags <= 0.0 {
            return None;
        }
        let steady = (lead.re * lead.re + lead.im * lead.im).sqrt() / mags;
        if steady < self.min_leader {
            return None;
        }
        let (t1, t2) = (self.mix_turn(905, 615), self.mix_turn(595, 305));
        let turn = |c: C| c.arg() * 1000.0 / (2.0 * std::f32::consts::PI);
        let off = turn(t1.add(t2));
        if off.abs() > MAX_OFFSET {
            return None;
        }
        // Both leaders on the same tone.
        if (turn(t1) - turn(t2)).abs() > 100.0 {
            return None;
        }
        // Bits: slot k (0 = start bit, 1..=8 data and parity, 9 = stop) spans
        // 300 - 30k .. 270 - 30k ms before the end; use its middle 24 ms.
        let slot = |k: usize, hz: f32| self.energy(hz + off, 297 - 30 * k, 273 - 30 * k);
        let mut contrast = 0.0;
        let mut total = 0.0;
        let mut code = 0u8;
        let mut ones = 0;
        for k in 0..10 {
            let (e1, e2, e0) = (slot(k, 1100.0), slot(k, 1200.0), slot(k, 1300.0));
            // Each slot counts the same, however loud (one strong slot must not carry a
            // timing where the rest are on the wrong tones).
            let sum = (e1 + e2 + e0).max(1e-20);
            total += 1.0;
            // Judged together rather than slot by slot: in noise any one slot can look
            // wrong while the header as a whole is clear.
            if k == 0 || k == 9 {
                contrast += (e2 - 0.5 * (e1 + e0)) / sum;
            } else {
                let (hi, lo) = if e1 > e0 { (e1, e0) } else { (e0, e1) };
                contrast += (hi - 0.5 * (lo + e2)) / sum;
                if e1 > e0 {
                    ones += 1;
                    if k < 8 {
                        code |= 1 << (k - 1);
                    }
                }
            }
        }
        if ones % 2 != 0 {
            return None;
        }
        crate::modes::by_vis(code)?;
        let bits = contrast / total;
        // Picture content can hold a steady tone a long time and then pass for a leader;
        // a very steady "leader" must be matched by clearer bits.
        if bits < self.min_bits + 0.2 * (steady - 0.3).max(0.0) {
            return None;
        }
        Some(Vis { code, offset_hz: off, end_ms: m, score: steady + bits, leader: steady, bits })
    }
}

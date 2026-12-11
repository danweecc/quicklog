//! Baseline decoder: an adaptive threshold with hysteresis, the dit from the 20th
//! percentile of recent marks, and fixed 2/5-dit gap rules. This is how most simple
//! decoders work (and close to SDRainer's tuned version); the soft decoder is measured
//! against it.

use crate::levels::Levels;
use crate::morse::{Tree, EMPTY};
use std::collections::VecDeque;

pub struct Classic {
    pub levels: Levels,
    tree: Tree,
    key: bool,
    run: f32,
    pending: f32,
    marks: VecDeque<f32>,
    unit: f32,
    code: u8,
    gap_done: u8,
    /// The current mark came after a long key-up (see `soft::FIRST_DAH`).
    first: bool,
    first_on: bool,
    first_t: f32,
    pub text: String,
}

impl Classic {
    pub fn new() -> Classic {
        Classic {
            levels: Levels::new(),
            tree: Tree::new(),
            key: false,
            run: 0.0,
            pending: 0.0,
            marks: VecDeque::new(),
            unit: 30.0,
            code: EMPTY,
            gap_done: 2,
            first: false,
            first_on: crate::knob("FIRST_DAH", crate::soft::FIRST_DAH as u8 as f32) > 0.0,
            first_t: crate::knob("FIRST_DAH_C", 1.5),
            text: String::new(),
        }
    }

    /// Dit length in ticks.
    pub fn unit(&self) -> f32 {
        self.unit
    }

    pub fn push(&mut self, a: f32) {
        self.levels.key = self.key;
        self.levels.unit = self.unit;
        self.levels.push(a);
        let raw = if self.levels.ready() && self.levels.mark() > 3.0 * self.levels.sigma() {
            let noise = 1.2533 * self.levels.sigma();
            let span = (self.levels.mark() - noise).max(0.0);
            let thr = noise + 0.35 * span;
            let h = 0.075 * span;
            if self.key {
                a > thr - h
            } else {
                a > thr + h
            }
        } else {
            false
        };
        self.run += 1.0;
        if raw != self.key {
            self.pending += 1.0;
            if self.pending >= (0.25 * self.unit).max(2.0) {
                let done = self.run - self.pending;
                if self.key {
                    self.mark_end(done);
                } else {
                    self.gap_done = 0;
                    self.first = self.first_on && done >= (0.8 / crate::TICK_S).max(12.0 * self.unit);
                }
                self.key = raw;
                self.run = self.pending;
                self.pending = 0.0;
            }
        } else {
            self.pending = 0.0;
        }
        if !self.key {
            self.in_gap(self.run);
        }
    }

    fn mark_end(&mut self, d: f32) {
        if d > 6.0 * self.unit {
            self.code = EMPTY;
            return;
        }
        self.marks.push_back(d);
        if self.marks.len() > 32 {
            self.marks.pop_front();
        }
        if self.marks.len() >= 2 {
            let mut v: Vec<f32> = self.marks.iter().copied().collect();
            v.sort_unstable_by(|a, b| a.total_cmp(b));
            let lo = v[(v.len() - 1) / 5];
            let hi = v[v.len() - 1];
            let est = if hi / lo > 4.0 { hi / 3.0 } else if hi / lo < 2.0 && hi > 2.0 * self.unit { hi / 3.0 } else { lo };
            self.unit += 0.2 * (est - self.unit);
            self.unit = self.unit.clamp(8.0, 100.0);
        }
        // The first element of an over may be clipped by the sender's TX switching.
        let dah = d >= if self.first { self.first_t } else { 2.0 } * self.unit;
        self.first = false;
        self.code = crate::morse::append(self.code, dah).unwrap_or(0);
    }

    fn in_gap(&mut self, g: f32) {
        if self.gap_done < 1 && g >= 2.0 * self.unit {
            self.gap_done = 1;
            if self.code != EMPTY {
                let c = if self.code == 0 { None } else { self.tree.char_of(self.code) };
                self.text.push(c.unwrap_or('\u{FFFD}'));
                self.code = EMPTY;
            }
        }
        if self.gap_done < 2 && g >= 5.0 * self.unit {
            self.gap_done = 2;
            if !self.text.is_empty() && !self.text.ends_with(' ') {
                self.text.push(' ');
            }
        }
    }

    /// Flush at the end of a recording.
    pub fn finish(&mut self) {
        if self.key {
            self.mark_end(self.run);
            self.key = false;
            self.gap_done = 0;
        }
        self.in_gap(1e9);
    }
}

impl Default for Classic {
    fn default() -> Self {
        Self::new()
    }
}

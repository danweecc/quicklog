//! Noise and mark levels of the envelope, and the per-tick evidence of key-down.
//!
//! Noise alone gives a Rayleigh envelope with scale σ; a carrier of amplitude A in that
//! noise gives a Rician envelope. σ comes from a low percentile of the recent envelope
//! (CW is key-up more than half the time), and A from the mean power of the loudest
//! part. Neither needs a hard key-down decision.

use crate::TICK_S;

/// Fading hold (after EA5JLJ's SKIM): between overs the mark level is held instead of
/// decaying toward the noise, and only while the station is keying (within `KEY_GAP` dits
/// of a key edge) does it fall, toward `KEY_FLOOR` times the mean noise envelope with a
/// time constant of `KEY_TAU` dits. Left to decay in a pause, the level is down near the
/// noise when the next over starts, the filter's tails and the noise in the first gaps
/// then count as mark, and the first CQ reads as GQ; held through the pause, it isn't.
/// Falling while keying, faded marks still count as marks.
pub const FADE_HOLD: bool = false;
const KEY_GAP: f32 = 7.0;
const KEY_FLOOR: f32 = 4.0;
const KEY_TAU: f32 = 16.0;
/// Fade tracking: the mark amplitude is followed through QSB by a small forward filter over
/// fade steps (`FT_STEP_DB` apart, from `FT_TOP_DB` above to `FT_BOTTOM_DB` below a slowly
/// falling peak level). Each tick the fade may move a step (chance `FT_MOVE`) or jump
/// anywhere (`FT_JUMP`); it is learned only from ticks the decoder takes as key-down (well
/// inside a mark: `FT_DELAY` ticks back, tempered by `FT_TEMPER`), and held between overs.
/// The evidence then weighs key-down against the amplitudes the recent marks make likely
/// (each with the −6 and −12 dB faded marks of `fade_mix`) instead of the plain level, which
/// in a fade stays up at the last peak, so that faded marks read as gaps. Only between
/// `FT_MIN_SNR` and `FT_MAX_SNR`; the characters' confidence (the squelch, the speed's trust)
/// still comes from the plain evidence.
pub const FADE_TRACK: bool = true;
const FT_STEP_DB: f32 = 1.5;
const FT_TOP_DB: f32 = 3.0;
const FT_BOTTOM_DB: f32 = 24.0;
const FT_MOVE: f32 = 0.04;
const FT_JUMP: f32 = 0.002;
/// Used only while the plain mark SNR (`snr_db`) is within these, dB: a weak signal's
/// decisions are too unsure to learn the fade from, and a strong one is clear of the noise
/// even in a fade.
const FT_MIN_SNR: f32 = 6.0;
const FT_MAX_SNR: f32 = 20.0;
/// The peak level the fade is measured from falls with this time constant, s.
const FT_REF_S: f32 = 5.0;

/// Mean of the Rayleigh noise envelope, in σ.
const NOISE_MEAN: f32 = 1.2533;

pub struct Levels {
    win: Vec<f32>,
    pos: usize,
    filled: usize,
    since: usize,
    sigma: f32,
    mark: f32,
    decay: f32,
    /// Slower decay while nothing is being sent.
    hold: f32,
    sending: bool,
    /// The level of the last over heard, kept through our own sending: what we send says
    /// nothing of the other station's level, and the reply then starts at theirs. Left to
    /// fall toward the noise, the level puts the key-down threshold low, the filter's
    /// tails count as mark, and the reply's first dit reads as a dah (R as G).
    held: f32,
    held_decay: f32,
    /// Very slow decay of `held`, and of the mark level while waiting for the reply.
    wait_hold: f32,
    /// Our sending has ended and the reply hasn't started yet.
    waiting: bool,
    /// We are transmitting (set by the caller).
    pub tx: bool,
    was_tx: bool,
    /// Ticks since we stopped transmitting: what we sent is left out of the mark level.
    since_tx: usize,
    /// The last few envelope samples, for a quick rise of the mark level.
    short: [f32; 8],
    /// Share of mark ticks allowed to be faded (0 = none).
    pub fade_mix: f32,
    /// Seconds of envelope the mark level is taken from.
    pub mark_window_s: f32,
    /// The decoder's key state and dit length (ticks, 0 = not known), set by the caller
    /// before each `push`; for the fading hold.
    pub key: bool,
    pub unit: f32,
    was_key: bool,
    since_edge: usize,
    fade_hold: bool,
    key_gap: f32,
    key_floor: f32,
    key_tau: f32,
    /// Bench only: the true mark amplitude, set by the caller each tick (0 = not known).
    pub oracle: f32,
    /// Fade tracking (see `FADE_TRACK`): amplitude of each fade step relative to the
    /// peak level, the chance of (key down, step) and (key up, step), and the evidence of
    /// the last tick.
    ft: bool,
    ft_gain: Vec<f32>,
    ft_down: Vec<f32>,
    ft_skip: usize,
    ft_step: f32,
    ft_live: bool,
    ft_delay: usize,
    ft_hist: Vec<f32>,
    ft_temper: f32,
    ticks: usize,
    ft_ref: f32,
    ft_ref_decay: f32,
    ft_move: f32,
    ft_jump: f32,
    ft_llr: f32,
    ft_a: f32,
}

impl Levels {
    pub fn new() -> Levels {
        let n = (3.0 / TICK_S) as usize;
        Levels {
            win: vec![0.0; n],
            pos: 0,
            filled: 0,
            since: 0,
            sigma: 0.0,
            mark: 0.0,
            decay: (-TICK_S / crate::knob("MARK_DECAY", 0.3)).exp(),
            hold: (-TICK_S / crate::knob("MARK_HOLD", 0.3)).exp(),
            wait_hold: (-TICK_S / crate::knob("WAIT_HOLD", 30.0)).exp(),
            waiting: false,
            sending: true,
            tx: false,
            was_tx: false,
            held: 0.0,
            held_decay: (-TICK_S / crate::knob("HELD_DECAY", 3.0)).exp(),
            since_tx: usize::MAX,
            short: [0.0; 8],
            fade_mix: 0.0,
            mark_window_s: 0.8,
            key: false,
            unit: 0.0,
            was_key: false,
            since_edge: usize::MAX,
            fade_hold: crate::knob("FADE_HOLD", FADE_HOLD as u8 as f32) > 0.0,
            key_gap: crate::knob("KEY_GAP", KEY_GAP),
            key_floor: crate::knob("KEY_FLOOR", KEY_FLOOR),
            key_tau: crate::knob("KEY_TAU", KEY_TAU),
            oracle: 0.0,
            ft: crate::knob("FADE_TRACK", FADE_TRACK as u8 as f32) > 0.0,
            ft_gain: {
                let (step, top, bottom) = (crate::knob("FT_STEP_DB", FT_STEP_DB), crate::knob("FT_TOP_DB", FT_TOP_DB), crate::knob("FT_BOTTOM_DB", FT_BOTTOM_DB));
                let n = ((top + bottom) / step).round() as usize + 1;
                (0..n).map(|i| 10f32.powf((top - i as f32 * step) / 20.0)).collect()
            },
            ft_down: Vec::new(),
            ft_skip: crate::knob("FT_SKIP", 3.0) as usize,
            ft_step: crate::knob("FT_STEP_DB", FT_STEP_DB),
            ft_live: false,
            ft_delay: (crate::knob("FT_DELAY", 8.0) as usize).max(1),
            ft_hist: vec![0.0; (crate::knob("FT_DELAY", 8.0) as usize).max(1)],
            ft_temper: crate::knob("FT_TEMPER", 0.3),
            ticks: 0,
            ft_ref: 0.0,
            ft_ref_decay: (-TICK_S / crate::knob("FT_REF_S", FT_REF_S)).exp(),
            ft_move: crate::knob("FT_MOVE", FT_MOVE),
            ft_jump: crate::knob("FT_JUMP", FT_JUMP),
            ft_llr: 0.0,
            ft_a: 0.0,
        }
    }

    /// One tick of the fade tracker: predict, take the evidence of key-down for envelope
    /// `a` against the fades the recent marks make likely, then, if the decoder takes the
    /// key to be down, learn the fade from it.
    fn fade_track(&mut self, a: f32) {
        let n = self.ft_gain.len();
        if self.ft_down.len() != n {
            self.ft_down = vec![1.0 / n as f32; n];
        }
        let rose = self.mark > 1.41 * self.ft_ref * self.ft_ref_decay;
        self.ft_ref = (self.ft_ref * self.ft_ref_decay).max(self.mark);
        if !self.ready() || self.ft_ref <= 0.0 {
            self.ft_llr = 0.0;
            return;
        }
        // Follow the fade only while a signal is there; between overs hold it.
        let live = self.sending && !self.waiting && !self.tx;
        // A new over, or one much louder: start from the plain level.
        if (live && !self.ft_live) || rose {
            let top = (crate::knob("FT_TOP_DB", FT_TOP_DB) / self.ft_step).round();
            for (i, v) in self.ft_down.iter_mut().enumerate() {
                *v = (-0.5 * (i as f32 - top).powi(2)).exp();
            }
            let total: f32 = self.ft_down.iter().sum();
            self.ft_down.iter_mut().for_each(|v| *v /= total);
        }
        self.ft_live = live;
        // The fade: a step up or down, now and then a jump anywhere.
        let mv = if live { self.ft_move } else { 0.0 };
        let jmp = if live { self.ft_jump } else { 0.0 };
        let jump = jmp / n as f32;
        let old = self.ft_down.clone();
        for i in 0..n {
            let lo = if i > 0 { old[i - 1] } else { old[i] };
            let hi = if i + 1 < n { old[i + 1] } else { old[i] };
            self.ft_down[i] = (1.0 - 2.0 * mv - jmp) * old[i] + mv * (lo + hi) + jump;
        }
        // Evidence of key-down at each fade step (against key-up), in logs.
        let s2 = self.sigma * self.sigma;
        let r = self.ft_ref;
        let l: Vec<f32> = self.ft_gain.iter().map(|g| {
            let amp = g * r;
            -amp * amp / (2.0 * s2) + ln_i0(a * amp / s2)
        }).collect();
        let m = l.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let mut num = 0.0;
        let mut mean = 0.0;
        // Each fade step also stands for the faded marks of `fade_mix` (−6 and −12 dB).
        let w = self.fade_mix.max(0.0);
        let k6 = (6.0 / self.ft_step).round() as usize;
        for i in 0..n {
            let f = self.ft_down[i];
            let e = |j: usize| (l[j.min(n - 1)] - m).exp();
            num += f * ((1.0 - w) * e(i) + 0.6 * w * e(i + k6) + 0.4 * w * e(i + 2 * k6));
            mean += f * self.ft_gain[i];
        }
        self.ft_a = mean * r;
        self.ft_llr = (m + num.ln()).clamp(-30.0, 30.0);
        // Learn from the ticks the decoder takes as key-down, past the rise and well before
        // the fall: a tick `ft_delay` back, if the key is down from before it until now.
        let d = self.ft_delay;
        self.ft_hist[self.ticks % d] = a;
        self.ticks += 1;
        if live && self.key && self.since_edge >= self.ft_skip + d && self.ticks > d {
            let a = self.ft_hist[self.ticks % d];
            let l: Vec<f32> = self.ft_gain.iter().map(|g| {
                let amp = g * r;
                self.ft_temper * (-amp * amp / (2.0 * s2) + ln_i0(a * amp / s2))
            }).collect();
            let m = l.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            let mut total = 0.0;
            let clip = -crate::knob("FT_CLIP", 1e9);
            for i in 0..n {
                self.ft_down[i] *= (l[i] - m).max(clip).exp();
                total += self.ft_down[i];
            }
            if !(total > 0.0) || !total.is_finite() {
                self.ft_down.clear();
                return;
            }
            self.ft_down.iter_mut().for_each(|v| *v /= total);
        }
    }

    /// The fade tracker's mark amplitude (0 when off).
    pub fn fade_mark(&self) -> f32 {
        if self.ft { self.ft_a } else { 0.0 }
    }

    /// Noise envelope scale σ.
    pub fn sigma(&self) -> f32 {
        self.sigma
    }
    /// Estimated mark amplitude A.
    pub fn mark(&self) -> f32 {
        self.mark
    }
    /// Our sending has ended and the reply hasn't started yet.
    pub fn waiting(&self) -> bool {
        self.waiting
    }
    pub fn ready(&self) -> bool {
        self.filled >= self.win.len() / 10 && self.sigma > 0.0
    }
    /// Signal-to-noise of the marks in the filter bandwidth, dB (A² / 2σ²).
    pub fn snr_db(&self) -> f32 {
        if self.sigma > 0.0 && self.mark > 0.0 {
            10.0 * (self.mark * self.mark / (2.0 * self.sigma * self.sigma)).log10()
        } else {
            f32::NEG_INFINITY
        }
    }

    pub fn push(&mut self, a: f32) {
        let n = self.win.len();
        self.win[self.pos] = a;
        self.pos = (self.pos + 1) % n;
        self.filled = (self.filled + 1).min(n);
        self.since += 1;
        self.since_edge = if self.key != self.was_key { 0 } else { self.since_edge.saturating_add(1) };
        self.was_key = self.key;
        let keying = self.unit > 0.0 && (self.since_edge as f32) < self.key_gap * self.unit;
        if self.waiting {
            self.mark *= self.wait_hold;
        } else if self.fade_hold {
            if keying {
                let floor = self.key_floor * NOISE_MEAN * self.sigma;
                if self.mark > floor {
                    self.mark += (floor - self.mark) / (self.key_tau * self.unit);
                }
            } else {
                self.mark *= self.wait_hold;
            }
        } else {
            self.mark *= if self.sending { self.decay } else { self.hold };
        }
        self.since_tx = if self.tx { 0 } else { self.since_tx.saturating_add(1) };
        let heard = !self.tx && self.since_tx >= self.window();
        self.held *= if heard && self.sending { self.held_decay } else { self.wait_hold };
        if heard && self.sending {
            self.held = self.held.max(self.mark);
        }
        if self.was_tx && !self.tx {
            // Their level if we heard them (noise alone leaves it below 0.85 σ or so),
            // else a middling one: a strong signal soon raises it, and a weak one reads as
            // faded until it comes down.
            self.mark = if self.held > crate::knob("RESTORE_SIGMAS", 1.0) * self.sigma { self.held } else { crate::knob("NO_HELD", 7.0) * self.sigma };
            self.waiting = true;
        }
        self.waiting &= !self.tx;
        self.was_tx = self.tx;
        // Rise within a dit when an over starts: the 0.8 s window takes too long to fill,
        // and meanwhile the element gaps look like faded marks.
        self.short[self.pos % 8] = a;
        // Only while the level is down near the noise, i.e. at the start of an over.
        if self.sigma > 0.0 && self.mark < crate::knob("QUICK_BELOW", 0.0) * self.sigma {
            let mut v = self.short;
            v.sort_unstable_by(|a, b| a.total_cmp(b));
            let m = v[3];
            let quick = (m * m - 2.0 * self.sigma * self.sigma).max(0.0).sqrt();
            self.mark = self.mark.max(quick);
        }
        if self.since >= 25 || self.filled < n / 4 && self.since >= 5 {
            self.since = 0;
            self.update();
        }
        if self.ft {
            self.fade_track(a);
        }
    }

    fn window(&self) -> usize {
        ((self.mark_window_s / TICK_S) as usize).min(self.filled)
    }

    fn update(&mut self) {
        let mut v: Vec<f32> = self.win[..self.filled].to_vec();
        if v.len() < 10 {
            return;
        }
        v.sort_unstable_by(|a, b| a.total_cmp(b));
        let pct = |p: f32| v[((v.len() - 1) as f32 * p) as usize];
        // Rayleigh: the 20th percentile is 0.668 σ.
        let sigma = pct(0.2) / 0.668;
        // The mark level from the most recent part only, so it follows QSB.
        let window = self.window();
        let after_tx = !self.tx && self.since_tx < window;
        let recent = window.min(self.since_tx);
        if after_tx && recent < 10 {
            self.sigma = sigma;
            return;
        }
        let n = self.win.len();
        let mut r: Vec<f32> = (0..recent).map(|k| self.win[(self.pos + n - 1 - k) % n]).collect();
        r.sort_unstable_by(|a, b| a.total_cmp(b));
        let v = if r.len() >= 50 || after_tx { r } else { v };
        let top = &v[(v.len() as f32 * 0.75) as usize..];
        let p2 = top.iter().map(|x| x * x).sum::<f32>() / top.len() as f32;
        // Pure noise gives E[a² | top quarter] = 2σ²(1 + ln 4); only power above that is signal.
        let a = (p2 - 2.0 * sigma * sigma * 2.386).max(0.0).sqrt();
        self.sigma = sigma;
        self.sending = a > crate::knob("HOLD_SIGMAS", 2.0) * sigma;
        // The reply has started (only what came after our sending is in the window by now).
        if self.sending {
            self.waiting = false;
        }
        // Rise at once, fall with 750 ms so a fade doesn't drop the level mid-word.
        // Never below a level the decoder could copy at all: with the mark estimate down
        // at the noise (between overs), noise reads as key-down as often as key-up, and a
        // phantom slow "mark" then swallows the next over's first element.
        self.mark = self.mark.max(a).max(crate::knob("MARK_FLOOR", 0.2) * sigma);
    }

    /// `llr` without fade tracking.
    pub fn llr_plain(&self, a: f32) -> f32 {
        self.llr_of(a, false)
    }

    /// Log-likelihood ratio ln p(a | key down) − ln p(a | key up).
    pub fn llr(&self, a: f32) -> f32 {
        self.llr_of(a, self.ft)
    }

    fn llr_of(&self, a: f32, ft: bool) -> f32 {
        if !self.ready() {
            return 0.0;
        }
        let ft_mix = if ft && self.oracle <= 0.0 { crate::knob("FT_MIX", 1.0) } else { 0.0 };
        // Only in a fade: the tracked level well below the plain one.
        let engage = crate::knob("FT_ENGAGE", 0.0);
        // Not for a strong signal: a fade leaves it clear anyway, and the faint fade steps'
        // evidence, many times that of the noise, would take the gaps between dits as marks.
        let snr = self.snr_db();
        let strong = self.ft_live && snr >= crate::knob("FT_MIN_SNR", FT_MIN_SNR) && snr <= crate::knob("FT_MAX_SNR", FT_MAX_SNR);
        if ft_mix >= 1.0 && strong && (engage <= 0.0 || self.ft_a < 10f32.powf(-engage / 20.0) * self.mark) {
            // Worked out in `push` for this same `a`.
            return self.ft_llr;
        }
        let s2 = self.sigma * self.sigma;
        let mark = if self.oracle > 0.0 { self.oracle } else { self.mark };
        let one = |amp: f32| -amp * amp / (2.0 * s2) + ln_i0(a * amp / s2);
        if self.fade_mix <= 0.0 {
            return one(mark).clamp(-30.0, 30.0);
        }
        // A mark may be faded: mix full, half (−6 dB) and quarter (−12 dB) amplitude.
        let w = self.fade_mix;
        let l = [
            ((1.0 - w) as f32).ln() + one(mark),
            (0.6 * w).ln() + one(0.5 * mark),
            (0.4 * w).ln() + one(0.25 * mark),
        ];
        let m = l.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let base = m + l.iter().map(|x| (x - m).exp()).sum::<f32>().ln();
        if ft_mix > 0.0 && ft_mix < 1.0 {
            let (x, y) = ((1.0 - ft_mix).ln() + base, ft_mix.ln() + self.ft_llr);
            let m = x.max(y);
            return (m + ((x - m).exp() + (y - m).exp()).ln()).clamp(-30.0, 30.0);
        }
        base.clamp(-30.0, 30.0)
    }
}

impl Default for Levels {
    fn default() -> Self {
        Self::new()
    }
}

/// ln I0(x), the modified Bessel function of order 0.
fn ln_i0(x: f32) -> f32 {
    if x < 3.75 {
        let t = (x / 3.75).powi(2);
        (1.0 + t * (3.5156229 + t * (3.0899424 + t * (1.2067492 + t * (0.2659732 + t * (0.0360768 + t * 0.0045813))))))
            .ln()
    } else {
        let t = 3.75 / x;
        x - 0.5 * x.ln()
            + (0.39894228
                + t * (0.01328592
                    + t * (0.00225319
                        + t * (-0.00157565
                            + t * (0.00916281 + t * (-0.02057706 + t * (0.02635537 + t * (-0.01647633 + t * 0.00392377))))))))
                .ln()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn i0() {
        assert!((super::ln_i0(0.0)).abs() < 1e-6);
        assert!((super::ln_i0(1.0) - 1.2660659f32.ln()).abs() < 1e-4);
        assert!((super::ln_i0(5.0) - 27.239872f32.ln()).abs() < 1e-3);
    }
}

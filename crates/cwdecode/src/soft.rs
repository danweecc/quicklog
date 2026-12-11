//! Soft-decision decoder: a beam search over a model of hand-sent Morse.
//!
//! Each hypothesis says: the key is up or down, for how many ticks so far, how long a
//! dit is (this sender's speed right now), which elements of the current character have
//! been sent, and what text came before. Every tick each hypothesis either continues or
//! ends its current element or gap, scored by
//!
//! * the evidence: the log-likelihood that the key is down at this tick, and
//! * the timing: how likely this duration is for a dit, dah, or each kind of gap, at
//!   the hypothesis' own speed (log-normal around 1, 3 / 1, 3, 7 dits, plus a long
//!   "pause" between overs).
//!
//! Only paths that spell valid characters survive. The speed is updated after every
//! element inside each hypothesis, so it follows a sender from character to character.
//! Equal states are merged (Viterbi) and the best `beam` are kept.

use crate::morse::{Tree, EMPTY};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Params {
    pub beam: usize,
    /// Weight of each tick's evidence (ticks are correlated by the matched filter).
    pub evidence: f32,
    /// Log-normal spread of marks and of gaps.
    pub mark_spread: f32,
    pub gap_spread: f32,
    /// How fast a hypothesis' speed follows its elements and its gaps.
    pub follow_mark: f32,
    pub follow_gap: f32,
    /// Dit length limits, ticks.
    pub unit_min: f32,
    pub unit_max: f32,
    /// Mean extra length of a pause beyond 10 dits, ticks.
    pub pause_tau: f32,
    /// Gap kind priors: element, character, word, pause.
    pub gap_prior: [f32; 4],
    pub dah_ratio: f32,
    /// Hypotheses kept at each speed (about ±10%) beyond the beam.
    pub per_speed: usize,
    /// Score penalty for trying every speed after a pause.
    pub respawn: f32,
    /// Log prior of an element lost in a fade (a dit or dah keyed but not heard); minus
    /// infinity: never guess one.
    pub lost: f32,
    /// How far a lost element's ticks count as keyed: the faint energy left of it.
    pub lost_ev: f32,
    /// Median length (dits) of the first dah of an over, 0 = as any other (see `FIRST_DAH`).
    pub first_dah: f32,
    /// A lost element's ticks must average this much more evidence than the rest of its gap.
    pub lost_min: f32,
    /// Dips inside a mark (see `DIP`): log prior of one, the share of its ticks' key-up
    /// evidence that still counts, and its longest, in dits; `dip_max` 0 = off.
    pub dip_prior: f32,
    pub dip_frac: f32,
    pub dip_max: f32,
    /// Weight of the QSO language model (see `lm`) on each character ended; 0 = off.
    pub lm: f32,
    /// Score added to each character ended while the model is on (balances its cost).
    pub lm_bonus: f32,
    /// Characters of text history that keep hypotheses apart (so readings that differ in
    /// them both stay in the beam for the model to choose between).
    pub lm_key: usize,
}

/// Dips inside a mark: QSB faster than the keying takes a dah down for a moment and back
/// (test6, VU2JFS: J's dahs read as dits and gaps). A mark may go on through a dip of at
/// most `DIP_MAX` dits, only `DIP_FRAC` of its key-up evidence counting there, for
/// `DIP_PRIOR` once; it can't end in one.
///
/// Off: tried on 2026-12-07 it fixed nothing in test6 at any setting (a dip and a real
/// gap inside a letter look the same in the envelope), and cheap enough to take hold it
/// read dits and gaps as dahs (`i` as `t`): synthetic QSB 54.3% → 58.0%.
pub const DIP: bool = false;

/// What a character made by a guessed lost element reads as without it: one or two
/// characters, and a word space where the gap holding the lost element was long enough.
pub type Alt = [Option<char>; 3];

/// `Params::lost` when guessing lost elements is on.
pub const LOST_PRIOR: f32 = -8.0;

/// Clipped first dah (after EA5JLJ's SKIM): a transmitter on semi break-in takes a few
/// tens of ms to come on, so the first element of an over arrives cut short ("TEST" as
/// "EEST"). For the first element after a key-up of `FIRST_GAP_S` and at least
/// `FIRST_GAP_DITS`, a dah is taken to be centred at `FIRST_DAH_T`² dits rather than at
/// the dah ratio, which moves the dit/dah boundary from √3 ≈ 1.7 dits down to
/// `FIRST_DAH_T`.
pub const FIRST_DAH: bool = false;
const FIRST_DAH_T: f32 = 1.5;
const FIRST_GAP_S: f32 = 0.8;
const FIRST_GAP_DITS: f32 = 12.0;

impl Default for Params {
    fn default() -> Self {
        Params {
            beam: 150,
            evidence: 0.9,
            mark_spread: 0.28,
            gap_spread: 0.35,
            follow_mark: 0.25,
            follow_gap: 0.12,
            unit_min: 12.0,
            unit_max: crate::knob("UNIT_MAX", 150.0),
            pause_tau: 500.0,
            gap_prior: [0.55, 0.28, 0.14, 0.03],
            dah_ratio: 3.0,
            per_speed: 6,
            respawn: crate::knob("RESPAWN", 6.0),
            lost: crate::knob("LOST", f32::NEG_INFINITY),
            lost_ev: crate::knob("LOST_EV", 0.1),
            lost_min: crate::knob("LOST_MIN", 3.0),
            dip_prior: crate::knob("DIP_PRIOR", -3.0),
            dip_frac: crate::knob("DIP_FRAC", 0.3),
            dip_max: if crate::knob("DIP", DIP as u8 as f32) > 0.0 { crate::knob("DIP_MAX", 0.8) } else { 0.0 },
            first_dah: if crate::knob("FIRST_DAH", FIRST_DAH as u8 as f32) > 0.0 { crate::knob("FIRST_DAH_T", FIRST_DAH_T).powi(2) } else { 0.0 },
            lm: crate::knob("LM", 0.0),
            lm_bonus: crate::knob("LM_BONUS", 0.0),
            lm_key: crate::knob("LM_KEY", 2.0) as usize,
        }
    }
}

struct TextNode {
    ch: char,
    /// Signal-to-noise when the character was decoded, dB.
    snr: f32,
    /// Mean evidence over the character's marks (how sure we are it was keyed).
    q: f32,
    /// The same with fade tracking (see `levels::FADE_TRACK`; as `q` without).
    qf: f32,
    /// Tick at which it was decoded.
    at: u64,
    /// How far the character's marks stood above the frequencies beside them, dB.
    contrast: f32,
    /// A space that ended an over (a pause well beyond a word gap).
    pause: bool,
    /// Some of its marks came while we were transmitting.
    tx: bool,
    /// A guessed lost element made it; what it reads as without (one or two characters).
    alt: Option<Alt>,
    prev: Option<Rc<TextNode>>,
}

/// One decoded character with what the decoder knew about it.
#[derive(Clone, Copy, Debug)]
pub struct Ch {
    pub ch: char,
    /// Mean evidence over the character's marks.
    pub q: f32,
    /// The same with fade tracking (as `q` without).
    pub qf: f32,
    /// Seconds into the stream at which it was decoded (its gap had ended).
    pub at: f32,
    /// How far the character's marks stood above the frequencies beside them, dB.
    pub contrast: f32,
    /// SNR when it was decoded, dB.
    pub snr: f32,
    /// For a space: it was a pause between overs.
    pub pause: bool,
    /// Some of its marks came while we were transmitting (for a space: the character
    /// before it did).
    pub tx: bool,
    /// A guessed lost element made this character; it reads as these without the guess.
    pub alt: Option<Alt>,
}

#[derive(Clone)]
struct Hyp {
    down: bool,
    dur: u32,
    unit: f32,
    code: u8,
    text: Option<Rc<TextNode>>,
    last: char,
    score: f32,
    /// Evidence summed over the current character's mark ticks, and their count.
    ev_sum: f32,
    ev_n: u16,
    /// The evidence as pushed (with fade tracking), summed over the same ticks.
    evf_sum: f32,
    /// Power on and beside the frequency, summed over the same ticks (display only).
    on: f32,
    beside: f32,
    /// One of the current character's mark ticks came while we were transmitting.
    tx: bool,
    /// Position (1-based) of a guessed lost element in `code`, 0 for none.
    lost_at: u8,
    /// Without the guess, the gap that held it would read as a word gap.
    lost_space: bool,
    /// This mark is the first element after a long key-up (it may be clipped).
    first: bool,
    /// Ticks of this mark spent in dips, and whether the last tick was one.
    dip: u16,
    in_dip: bool,
    /// Text history for the language model (`lm::push`).
    hist: u64,
    /// Where the text is in its current word (see `lexicon`).
    wp: crate::lexicon::WordPos,
}

/// The dictionary from `WORDS=<file>` (bench builds only), with the bench's weights.
fn bench_words() -> Option<crate::lexicon::Words> {
    #[cfg(feature = "tune")]
    {
        static LEX: std::sync::OnceLock<Option<std::sync::Arc<crate::lexicon::Lexicon>>> = std::sync::OnceLock::new();
        let l = LEX.get_or_init(|| std::env::var("WORDS").ok().and_then(|p| crate::lexicon::Lexicon::from_file(p.as_ref()).ok()).map(std::sync::Arc::new));
        if let Some(l) = l {
            let mut p = WORD_PARAMS;
            p.wb = crate::knob("WB", p.wb);
            p.oov = crate::knob("OOV", p.oov);
            p.oovc = p.oov;
            p.pb = crate::knob("PB", p.pb);
            p.run = crate::knob("RUN", p.run);
            return Some(crate::lexicon::Words::new(l.clone(), p));
        }
    }
    None
}

/// The dictionary weights measured best for this decoder (real signals 0.189 → 0.177 with
/// the language model at 0.4).
pub const WORD_PARAMS: crate::lexicon::WordParams = crate::lexicon::WordParams { wb: 1.0, oov: 1.0, oovc: 1.0, pb: 0.3, run: 0.0, br: 0.0, brc: 1.0, learn: 0.0 };

impl Hyp {
    fn contrast(&self) -> f32 {
        if self.beside > 0.0 { 10.0 * (self.on / self.beside).max(1e-6).log10() } else { 99.0 }
    }
}

pub struct Soft {
    pub p: Params,
    tree: Tree,
    hyps: Vec<Hyp>,
    next: Vec<Hyp>,
    index: HashMap<(bool, u32, u8, i32, bool, bool, bool, u64), usize>,
    memo: crate::lm::Memo,
    grid: Vec<f32>,
    ln_gap_w: [f32; 4],
    ticks: u64,
    /// Current SNR, set by the caller; stored with each character.
    pub snr: f32,
    llr: f32,
    llr_f: f32,
    /// This tick's power on and beside the frequency, set by the caller (0 = not measured).
    pub on: f32,
    pub beside: f32,
    /// We are transmitting this tick, set by the caller (with allowance for the filters'
    /// delay); stored with each character whose marks it touches.
    pub tx: bool,
    /// The other station's speed (dit, ticks) while last heard clearly, set by the caller
    /// (0 = not known): a new over is tried at it too. Noise in a long pause reads as
    /// stray dits that pull the speed away, and the reply's first dit then reads as a dah.
    pub rx_unit: f32,
    /// Running sum of the evidence over the last `HIST` ticks (for lost elements).
    cum: Vec<f64>,
    /// Characters whose marks averaged less evidence than this are left out of `text`.
    pub min_q: f32,
    trust_q: f32,
    /// `FIRST_GAP_S` in ticks.
    first_gap: f32,
    /// This tick's evidence without fade tracking, set by the caller when it differs from
    /// what is pushed: the characters' confidence is taken from it.
    pub plain_llr: Option<f32>,
    /// The word dictionary, if one is set.
    pub words: Option<crate::lexicon::Words>,
}

const NEG: f32 = f32::NEG_INFINITY;
const HIST: usize = 8192;

impl Soft {
    pub fn new(p: Params) -> Soft {
        let n = crate::knob("GRID", 12.0) as usize;
        let grid: Vec<f32> =
            (0..n).map(|i| p.unit_min * (p.unit_max / p.unit_min).powf(i as f32 / (n - 1) as f32)).collect();
        let hyps = grid
            .iter()
            .map(|&u| Hyp { down: false, dur: 4000, unit: u, code: EMPTY, text: None, last: ' ', score: 0.0, ev_sum: 0.0, ev_n: 0, evf_sum: 0.0, on: 0.0, beside: 0.0, tx: false, lost_at: 0, lost_space: false, first: false, dip: 0, in_dip: false, hist: crate::lm::START, wp: Default::default() })
            .collect();
        let ln_gap_w = p.gap_prior.map(|w| w.ln());
        Soft { p, tree: Tree::new(), hyps, next: Vec::new(), index: HashMap::new(), grid, ln_gap_w, ticks: 0, cum: vec![0.0; HIST], snr: 99.0, llr: 0.0, llr_f: 0.0, on: 0.0, beside: 0.0, tx: false, rx_unit: 0.0, min_q: crate::knob("MIN_Q", f32::NEG_INFINITY), trust_q: crate::knob("TRUST_Q", 1.0), first_gap: crate::knob("FIRST_GAP_S", FIRST_GAP_S) / crate::TICK_S, plain_llr: None, memo: Default::default(), words: bench_words() }
    }

    /// Dit length (ticks) of the best hypothesis.
    pub fn unit(&self) -> f32 {
        self.best().map(|h| h.unit).unwrap_or(30.0)
    }

    /// The character the best hypothesis has keyed but not yet ended (it is ended by the
    /// gap after it, which takes a while to be sure of), if the key is up.
    pub fn pending(&self) -> Option<char> {
        self.pending_tx().map(|p| p.0)
    }

    /// `pending`, and whether its marks came while we were transmitting.
    pub fn pending_tx(&self) -> Option<(char, bool)> {
        let h = self.best()?;
        if h.down || h.code == EMPTY {
            return None;
        }
        self.tree.char_of(h.code).map(|c| (c, h.tx))
    }

    /// The best hypothesis is in a pause (key up for over ten dits): nothing being sent.
    pub fn in_pause(&self) -> bool {
        self.best().map(|h| !h.down && h.dur as f32 > 10.0 * h.unit).unwrap_or(true)
    }

    pub fn key_down(&self) -> bool {
        self.best().map(|h| h.down).unwrap_or(false)
    }

    fn best(&self) -> Option<&Hyp> {
        self.hyps.iter().max_by(|a, b| a.score.total_cmp(&b.score))
    }

    /// The best hypothesis' text so far (it may still change in the last few characters).
    pub fn text(&self) -> String {
        self.text_above(f32::NEG_INFINITY)
    }

    /// The last `max` characters with their confidence (mean evidence over the character's
    /// marks; below about 1 is likely noise read as a character).
    pub fn text_q(&self, max: usize) -> Vec<(char, f32)> {
        let Some(h) = self.best() else { return Vec::new() };
        let mut v = Vec::new();
        let mut n = h.text.as_ref();
        while let Some(node) = n {
            if v.len() >= max {
                break;
            }
            v.push((node.ch, node.q));
            n = node.prev.as_ref();
        }
        v.reverse();
        v
    }

    /// The last `max` characters, oldest first.
    pub fn chars(&self, max: usize) -> Vec<Ch> {
        let Some(h) = self.best() else { return Vec::new() };
        let mut v = Vec::new();
        let mut n = h.text.as_ref();
        while let Some(node) = n {
            if v.len() >= max {
                break;
            }
            v.push(Ch { ch: node.ch, q: node.q, qf: node.qf, at: node.at as f32 * crate::TICK_S, contrast: node.contrast, snr: node.snr, pause: node.pause, tx: node.tx, alt: node.alt });
            n = node.prev.as_ref();
        }
        v.reverse();
        v
    }

    /// The text, leaving out characters decoded while the SNR was below `min_snr` dB
    /// (noise that the decoder read as E, T, I...).
    pub fn text_above(&self, min_snr: f32) -> String {
        let Some(h) = self.best() else { return String::new() };
        let mut v = Vec::new();
        let mut n = h.text.clone();
        while let Some(node) = n {
            if (node.snr >= min_snr && node.q >= self.min_q) || (node.ch == ' ' && v.last() != Some(&' ')) {
                v.push(node.ch);
            }
            n = node.prev.clone();
        }
        v.reverse();
        let mut s: String = v.into_iter().collect();
        if h.code != EMPTY {
            if let Some(c) = self.tree.char_of(h.code) {
                s.push(c);
            }
        }
        s
    }

    /// One tick of evidence: ln p(key down) − ln p(key up).
    pub fn push(&mut self, llr: f32) {
        self.ticks += 1;
        let last = self.cum[(self.ticks as usize - 1) % HIST];
        self.cum[self.ticks as usize % HIST] = last + llr as f64;
        let ev = self.p.evidence * llr;
        // How sure a character is (and how far it moves the speed) from the plain evidence.
        self.llr = self.plain_llr.take().unwrap_or(llr);
        self.llr_f = llr;
        let mut hyps = std::mem::take(&mut self.hyps);
        self.next.clear();
        self.index.clear();
        for h in hyps.drain(..) {
            if h.down {
                self.expand_mark(h, ev);
            } else {
                self.expand_gap(h, ev);
            }
        }
        self.hyps = hyps;
        self.prune();
    }

    fn add(&mut self, h: Hyp) {
        let ub = (h.unit.ln() / 0.04).round() as i32;
        // A guess is kept beside the plain reading: it may yet turn out not to be Morse.
        let hk = if self.p.lm > 0.0 && self.p.lm_key > 0 { h.hist & ((1u64 << (6 * self.p.lm_key.min(10))) - 1) } else { 0 };
        let key = (h.down, h.dur.min(5000), h.code, ub, h.lost_at > 0, h.first, h.in_dip, hk);
        match self.index.get(&key) {
            Some(&i) => {
                if self.next[i].score < h.score {
                    self.next[i] = h;
                }
            }
            None => {
                self.index.insert(key, self.next.len());
                self.next.push(h);
            }
        }
    }

    fn prune(&mut self) {
        let best = self.next.iter().map(|h| h.score).fold(NEG, f32::max);
        if !best.is_finite() {
            // Everything died (shouldn't happen): restart.
            let words = self.words.take();
            *self = Soft::new(self.p.clone());
            self.words = words;
            return;
        }
        self.next.retain(|h| h.score > best - 40.0);
        if self.next.len() > self.p.beam {
            // Keep the best overall, but also the best few at every speed, so a sender at a
            // different speed isn't crowded out by near-copies of the current favourite.
            self.next.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
            let per = self.p.per_speed;
            let mut count: HashMap<i32, usize> = HashMap::new();
            let mut kept = 0;
            let beam = self.p.beam;
            let mut i = 0;
            self.next.retain(|h| {
                i += 1;
                let b = (h.unit.ln() / 0.18).round() as i32;
                let c = count.entry(b).or_insert(0);
                *c += 1;
                let keep = i <= beam || *c <= per;
                kept += keep as usize;
                keep
            });
        }
        for h in &mut self.next {
            h.score -= best;
        }
        std::mem::swap(&mut self.hyps, &mut self.next);
    }

    fn expand_mark(&mut self, h: Hyp, ev: f32) {
        let d = h.dur as f32;
        let s = self.p.mark_spread;
        let dit = self.tree.can_append(h.code, false);
        let dah = self.tree.can_append(h.code, true);
        let dah_k = if h.first && self.p.first_dah > 0.0 { self.p.first_dah } else { self.p.dah_ratio };
        let kinds = [(dit, 1.0f32), (dah, dah_k)];
        let surv = |x: f32| -> f32 {
            let mut v = NEG;
            for (ok, k) in kinds {
                if ok.is_some() {
                    v = lse(v, LN_HALF + ln_q(lz(x + 0.5, k * h.unit, s)));
                }
            }
            v
        };
        let s_prev = surv(d - 1.0);
        let s_now = surv(d);
        // Continue the mark.
        if s_now.is_finite() {
            let mut c = h.clone();
            c.dur += 1;
            c.score += s_now - s_prev + ev;
            c.ev_sum += self.llr;
            c.evf_sum += self.llr_f;
            c.ev_n = c.ev_n.saturating_add(1);
            c.on += self.on;
            c.beside += self.beside;
            c.tx |= self.tx;
            c.in_dip = false;
            // Or through a dip: the key stays down while the signal fades for a moment.
            if self.p.dip_max > 0.0 && ev < 0.0 && ((h.dip + 1) as f32) <= self.p.dip_max * h.unit {
                let mut dp = c.clone();
                // A shallow dip (evidence a little below the key-up line) costs little, a
                // clear key-up (the noise alone) more.
                dp.score += (self.p.dip_frac - 1.0) * ev + if h.in_dip { 0.0 } else { self.p.dip_prior };
                dp.dip += 1;
                dp.in_dip = true;
                // The dip's ticks don't count toward how sure the character is.
                dp.ev_sum -= self.llr;
                dp.evf_sum -= self.llr_f;
                dp.ev_n -= 1;
                self.add(dp);
            }
            self.add(c);
        }
        // A mark doesn't end in a dip.
        if h.in_dip {
            return;
        }
        // End it as a dit or a dah.
        for (ok, k) in kinds {
            let Some(code) = ok else { continue };
            let lp = LN_HALF + ln_between(lz(d - 0.5, k * h.unit, s), lz(d + 0.5, k * h.unit, s)) - s_prev;
            if lp < -25.0 {
                continue;
            }
            // Follow the speed only as far as the marks are believed: noise read as a
            // character between overs must not drag the speed away.
            let trust = self.trust(&h);
            // A clipped dah says little of the speed: taken at its usual length.
            let k = if k == 1.0 { 1.0 } else { self.p.dah_ratio };
            let unit = (h.unit + trust * self.p.follow_mark * (d / k - h.unit)).clamp(self.p.unit_min, self.p.unit_max);
            self.add(Hyp { down: false, dur: 1, unit, code, score: h.score + lp, first: false, ..h.clone() });
        }
    }

    /// Word-dictionary score for `c` coming next in `n`'s text, and its word state moved on.
    #[inline]
    fn wd(&self, n: &mut Hyp, c: char) -> f32 {
        let Some(w) = &self.words else { return 0.0 };
        let (p, v) = w.step(&n.wp, c, false);
        n.wp = p;
        v
    }

    /// Language-model score for `c` coming next in `n`'s text, and the history moved on.
    #[inline]
    fn lm_emit(&mut self, n: &mut Hyp, c: char) -> f32 {
        if self.p.lm <= 0.0 {
            return 0.0;
        }
        let v = self.p.lm * (self.memo.ln_p(n.hist, c) + (crate::lm::V as f32).ln()) + self.p.lm_bonus;
        n.hist = crate::lm::push(n.hist, c);
        v
    }

    /// How far to let this hypothesis' current character move its speed: 0 for marks with
    /// no evidence, 1 from a mean evidence of `TRUST_Q` up.
    fn trust(&self, h: &Hyp) -> f32 {
        let q = if h.ev_n > 0 { h.ev_sum / h.ev_n as f32 } else { 0.0 };
        (q / self.trust_q).clamp(0.0, 1.0)
    }

    fn expand_gap(&mut self, h: Hyp, ev: f32) {
        let d = h.dur as f32;
        let s = self.p.gap_spread;
        let chr = self.tree.char_of(h.code);
        let empty = h.code == EMPTY;
        let can_grow = !empty && (self.tree.can_append(h.code, false).is_some() || self.tree.can_append(h.code, true).is_some());
        // element, character, word, pause
        let allowed = [can_grow, chr.is_some(), chr.is_some() || empty, chr.is_some() || empty];
        let ks = [1.0f32, 3.0, 7.0];
        let d0 = 10.0 * h.unit;
        let tau = self.p.pause_tau;
        let ln_s = |j: usize, x: f32| -> f32 {
            if j < 3 {
                ln_q(lz(x + 0.5, ks[j] * h.unit, s))
            } else if x + 0.5 <= d0 {
                0.0
            } else {
                -(x + 0.5 - d0) / tau
            }
        };
        let surv = |x: f32| -> f32 {
            let mut v = NEG;
            for j in 0..4 {
                if allowed[j] {
                    v = lse(v, self.ln_gap_w[j] + ln_s(j, x));
                }
            }
            v
        };
        let s_prev = surv(d - 1.0);
        let s_now = surv(d);
        if s_now.is_finite() {
            let mut c = h.clone();
            c.dur += 1;
            c.score += s_now - s_prev;
            self.add(c);
        }
        for j in 0..4 {
            if !allowed[j] {
                continue;
            }
            let lp_end = if j < 3 {
                ln_between(lz(d - 0.5, ks[j] * h.unit, s), lz(d + 0.5, ks[j] * h.unit, s))
            } else {
                let a = ln_s(3, d - 1.0);
                let b = ln_s(3, d);
                if b >= a {
                    NEG
                } else {
                    a + ln_1m_exp(b - a)
                }
            };
            let mut lp = self.ln_gap_w[j] + lp_end - s_prev + ev;
            if lp < -25.0 {
                continue;
            }
            let mut n = Hyp { down: true, dur: 1, score: 0.0, dip: 0, in_dip: false, ..h.clone() };
            n.first = self.p.first_dah > 0.0 && d >= self.first_gap.max(FIRST_GAP_DITS * h.unit);
            let (q, qf) = if h.ev_n > 0 { (h.ev_sum / h.ev_n as f32, h.evf_sum / h.ev_n as f32) } else { (0.0, 0.0) };
            match j {
                0 => {
                    n.unit = (h.unit + self.trust(&h) * self.p.follow_gap * (d - h.unit)).clamp(self.p.unit_min, self.p.unit_max);
                }
                _ => {
                    if let Some(c) = chr {
                        let Some(alt) = self.alt(h.code, h.lost_at, h.lost_space) else { continue };
                        lp += self.tree.prior[h.code as usize];
                        lp += self.lm_emit(&mut n, c);
                        n.text = Some(Rc::new(TextNode { ch: c, snr: self.snr, q, qf, at: self.ticks, contrast: h.contrast(), pause: false, tx: h.tx, alt, prev: n.text.take() }));
                        lp += self.wd(&mut n, c);
                        n.last = c;
                    }
                    if j >= 2 && n.last != ' ' && n.text.is_some() {
                        lp += self.lm_emit(&mut n, ' ');
                        n.text = Some(Rc::new(TextNode { ch: ' ', snr: self.snr, q: 99.0, qf: 99.0, at: self.ticks, contrast: 99.0, pause: j == 3, tx: h.tx, alt: None, prev: n.text.take() }));
                        lp += self.wd(&mut n, ' ');
                        n.last = ' ';
                    }
                    if j == 1 {
                        n.unit = (h.unit + self.trust(&h) * 0.5 * self.p.follow_gap * (d / 3.0 - h.unit))
                            .clamp(self.p.unit_min, self.p.unit_max);
                    }
                    n.code = EMPTY;
                    n.lost_at = 0;
                    n.lost_space = false;
                    n.ev_sum = 0.0;
                    n.evf_sum = 0.0;
                    n.ev_n = 0;
                    n.on = 0.0;
                    n.beside = 0.0;
                    n.tx = false;
                }
            }
            n.score = h.score + lp;
            n.ev_sum += self.llr;
            n.evf_sum += self.llr_f;
            n.ev_n = n.ev_n.saturating_add(1);
            n.on += self.on;
            n.beside += self.beside;
            n.tx |= self.tx;
            if j == 3 {
                // A new over may come from another station at another speed.
                for i in 0..self.grid.len() {
                    let u = self.grid[i];
                    self.add(Hyp { unit: u, score: n.score - self.p.respawn, ..n.clone() });
                }
                let near = crate::knob("RESPAWN_NEAR", 2.5);
                for f in [0.8f32, 1.25] {
                    let u = (n.unit * f).clamp(self.p.unit_min, self.p.unit_max);
                    self.add(Hyp { unit: u, score: n.score - near, ..n.clone() });
                }
                if self.rx_unit > 0.0 {
                    let u = self.rx_unit.clamp(self.p.unit_min, self.p.unit_max);
                    self.add(Hyp { unit: u, score: n.score - crate::knob("RX_UNIT", 2.5), ..n.clone() });
                }
            }
            self.add(n);
        }
        if self.p.lost.is_finite() && h.lost_at == 0 && !empty {
            self.expand_lost(&h, ev, s_prev, chr);
        }
    }

    /// The gap ending now held an element lost in a fade: the key goes down again for the
    /// element after it, in the same character (gap of 1 + lost + 1 dits), or for a new
    /// character with the lost one at the end of the last (1 + lost + 3) or the start of
    /// this (3 + lost + 1). The lost element's ticks count as keyed as far as `lost_ev`
    /// says: a dit faded to just under the noise is likelier than one gone without trace.
    fn expand_lost(&mut self, h: &Hyp, ev: f32, s_prev: f32, chr: Option<char>) {
        let d = h.dur as f32;
        let s = self.p.gap_spread;
        let (q, qf) = if h.ev_n > 0 { (h.ev_sum / h.ev_n as f32, h.evf_sum / h.ev_n as f32) } else { (0.0, 0.0) };
        // Read plainly, a gap this long would be a word gap (between 3 and 7 dits, nearer
        // the letter gap, which is twice as common).
        let wide = d >= 5.0 * h.unit;
        for (dah, k) in [(false, 1.0f32), (true, self.p.dah_ratio)] {
            let (f1, f3, f7) = (self.faint(h, 1.0, k), self.faint(h, 3.0, k), self.faint(h, 7.0, k));
            let faint = |at: f32| if at < 2.0 { f1 } else if at < 5.0 { f3 } else { f7 };
            let timing = |m: f32| ln_between(lz(d - 0.5, m * h.unit, s), lz(d + 0.5, m * h.unit, s));
            let base = h.score + self.p.lost - s_prev + ev;
            let start = |mut n: Hyp, this: &Soft| {
                n.down = true;
                n.dur = 1;
                n.dip = 0;
                n.in_dip = false;
                n.ev_sum += this.llr;
                n.evf_sum += this.llr_f;
                n.ev_n = n.ev_n.saturating_add(1);
                n.on += this.on;
                n.beside += this.beside;
                n.tx |= this.tx;
                n
            };
            if let Some(code) = self.tree.can_append(h.code, dah) {
                let grows = self.tree.can_append(code, false).is_some() || self.tree.can_append(code, true).is_some();
                // Inside the character.
                let lp = self.ln_gap_w[0] + timing(2.0 + k) + faint(1.0);
                if grows && lp > -25.0 {
                    let n = Hyp { code, lost_at: crate::morse::element_count(code) as u8, lost_space: wide, score: base + lp, ..h.clone() };
                    let n = start(n, self);
                    self.add(n);
                }
                // At the end of the last character, then a letter or word gap.
                let at = crate::morse::element_count(code) as u8;
                if let (Some(c), Some(_)) = (self.tree.char_of(code), self.alt(code, at, false)) {
                    for (j, g) in [(1, 3.0f32), (2, 7.0)] {
                        // The word gap is in the text either way after a word gap.
                        let alt = self.alt(code, at, j == 1 && wide).flatten();
                        // A lost dah and a letter gap is as long as a word gap: that is one.
                        if j == 1 && dah {
                            continue;
                        }
                        let lp = self.ln_gap_w[j] + self.tree.prior[code as usize] + timing(1.0 + k + g) + faint(1.0);
                        if lp > -25.0 {
                            let mut n = Hyp { code: EMPTY, score: base + lp, ev_sum: 0.0, ev_n: 0, evf_sum: 0.0, on: 0.0, beside: 0.0, tx: false, ..h.clone() };
                            n.text = Some(Rc::new(TextNode { ch: c, snr: self.snr, q, qf, at: self.ticks, contrast: h.contrast(), pause: false, tx: h.tx, alt, prev: n.text.take() }));
                            n.score += self.wd(&mut n, c);
                            n.last = c;
                            if j == 2 {
                                n.text = Some(Rc::new(TextNode { ch: ' ', snr: self.snr, q: 99.0, qf: 99.0, at: self.ticks, contrast: 99.0, pause: false, tx: h.tx, alt: None, prev: n.text.take() }));
                                n.score += self.wd(&mut n, ' ');
                                n.last = ' ';
                            }
                            let n = start(n, self);
                            self.add(n);
                        }
                    }
                }
            }
            // A letter or word gap, then lost at the start of this character.
            if let Some(c) = chr {
                let code = self.tree.can_append(EMPTY, dah).unwrap();
                for (j, g) in [(1, 3.0f32), (2, 7.0)] {
                    if j == 1 && dah {
                        continue;
                    }
                    let lp = self.ln_gap_w[j] + self.tree.prior[h.code as usize] + timing(g + k + 1.0) + faint(g);
                    if lp > -25.0 {
                        let mut n = Hyp { code, lost_at: 1, lost_space: j == 1 && wide, score: base + lp, ev_sum: 0.0, ev_n: 0, evf_sum: 0.0, on: 0.0, beside: 0.0, tx: false, ..h.clone() };
                        n.text = Some(Rc::new(TextNode { ch: c, snr: self.snr, q, qf, at: self.ticks, contrast: h.contrast(), pause: false, tx: h.tx, alt: None, prev: n.text.take() }));
                        n.score += self.wd(&mut n, c);
                        n.last = c;
                        if j == 2 {
                            n.text = Some(Rc::new(TextNode { ch: ' ', snr: self.snr, q: 99.0, qf: 99.0, at: self.ticks, contrast: 99.0, pause: false, tx: h.tx, alt: None, prev: n.text.take() }));
                            n.score += self.wd(&mut n, ' ');
                            n.last = ' ';
                        }
                        let n = start(n, self);
                        self.add(n);
                    }
                }
            }
        }
    }

    /// Evidence for a lost element of `k` dits, `at` dits into the gap ending now: how far
    /// its ticks stood above the rest of the gap (a faded dit leaves a trace).
    fn faint(&self, h: &Hyp, at: f32, k: f32) -> f32 {
        let n = h.dur as usize;
        let t = self.ticks as usize; // the gap is ticks t-n .. t-1
        let a = (at * h.unit).round() as usize;
        let b = ((at + k) * h.unit).round() as usize;
        // The element's place must lie inside the gap, clear of the marks either side (and
        // of the filter's ramps into them).
        if n >= HIST - 1 || n + 1 > t || b + (h.unit / 2.0) as usize > n {
            return NEG;
        }
        let c = |i: usize| self.cum[i % HIST];
        // Ticks [x, y) of the gap, summed.
        let sum = |x: usize, y: usize| c(t - n - 1 + y) - c(t - n - 1 + x);
        let half = ((h.unit / 2.0) as usize).max(1);
        if a < half {
            return NEG;
        }
        // A faded element is a bump: above the gap just before and just after it (a
        // signal's tail in the filter only falls away from the mark before).
        let mean = |x: usize, y: usize| sum(x, y) / (y - x) as f64;
        let lost = mean(a, b);
        let beside = mean(a - half, a).max(mean(b, b + half));
        let lift = lost - beside;
        if lift < self.p.lost_min as f64 {
            return NEG;
        }
        (self.p.lost_ev * self.p.evidence) * (lift * (b - a) as f64) as f32
    }

    /// What a character with a lost element guessed at `lost_at` reads as without it:
    /// `Some(None)` when nothing was guessed, `None` when that reading isn't Morse.
    fn alt(&self, code: u8, lost_at: u8, space: bool) -> Option<Option<Alt>> {
        if lost_at == 0 {
            return Some(None);
        }
        let n = crate::morse::element_count(code);
        let at = lost_at as u32;
        let after = n - at;
        let head = code >> (after + 1);
        let tail = (1u8 << after) | (code & ((1u8 << after) - 1));
        let part = |c: u8| if c == EMPTY { Some(None) } else { self.tree.char_of(c).map(Some) };
        let (a, b) = (part(head)?, part(tail)?);
        let sp = if space { Some(' ') } else { None };
        Some(Some(match (a, b) {
            (None, x) => [sp, x, None],
            (x, None) => [x, sp, None],
            (x, y) => [x, sp, y],
        }))
    }
}

const LN_HALF: f32 = -std::f32::consts::LN_2;

/// z-score of ln(x) for a log-normal with median m and spread s.
#[inline]
fn lz(x: f32, m: f32, s: f32) -> f32 {
    if x <= 0.0 {
        return f32::NEG_INFINITY;
    }
    (x / m).ln() / s
}

const QT_LO: f32 = -8.0;
const QT_HI: f32 = 40.0;
const QT_STEP: f32 = 0.01;

static QTABLE: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();

/// ln P(Z > z), from a table with linear interpolation (fast path of `ln_q_exact`).
#[inline]
fn ln_q(z: f32) -> f32 {
    if z <= QT_LO {
        return ln_q_exact(z);
    }
    if z >= QT_HI {
        return ln_q_exact(z);
    }
    let t = QTABLE.get_or_init(|| {
        let n = ((QT_HI - QT_LO) / QT_STEP) as usize + 2;
        (0..n).map(|i| ln_q_exact(QT_LO + i as f32 * QT_STEP)).collect()
    });
    let x = (z - QT_LO) / QT_STEP;
    let i = x as usize;
    let f = x - i as f32;
    t[i] + f * (t[i + 1] - t[i])
}

/// ln P(Z > z) for a standard normal, accurate in both tails.
#[inline]
fn ln_q_exact(z: f32) -> f32 {
    if z == f32::NEG_INFINITY {
        return 0.0;
    }
    if z == f32::INFINITY {
        return NEG;
    }
    let x = z as f64 / std::f64::consts::SQRT_2;
    // Numerical Recipes erfc, relative error < 1.2e-7 everywhere.
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.5 * ax);
    let poly = -ax * ax - 1.26551223
        + t * (1.00002368
            + t * (0.37409196
                + t * (0.09678418
                    + t * (-0.18628806
                        + t * (0.27886807 + t * (-1.13520398 + t * (1.48851587 + t * (-0.82215223 + t * 0.17087277))))))));
    let ln_erfc_abs = t.ln() + poly; // ln erfc(|x|)
    let v = if x >= 0.0 {
        ln_erfc_abs - std::f64::consts::LN_2
    } else {
        // Q = 1 − erfc(|x|)/2
        (1.0 - 0.5 * ln_erfc_abs.exp()).ln()
    };
    v as f32
}

/// ln P(a < Z < b).
#[inline]
fn ln_between(a: f32, b: f32) -> f32 {
    if b <= a {
        return NEG;
    }
    if a >= 0.0 {
        let qa = ln_q(a);
        qa + ln_1m_exp(ln_q(b) - qa)
    } else {
        // P = Q(-b) - Q(-a)
        let qb = ln_q(-b);
        qb + ln_1m_exp(ln_q(-a) - qb)
    }
}

/// ln(1 − e^x) for x ≤ 0.
#[inline]
fn ln_1m_exp(x: f32) -> f32 {
    if x >= 0.0 {
        NEG
    } else if x > -0.693 {
        (-x.exp_m1()).ln()
    } else {
        (-x.exp()).ln_1p()
    }
}

#[inline]
fn lse(a: f32, b: f32) -> f32 {
    if a == NEG {
        return b;
    }
    if b == NEG {
        return a;
    }
    let m = a.max(b);
    m + ((a - m).exp() + (b - m).exp()).ln()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tails() {
        assert!((ln_q(0.0) - 0.5f32.ln()).abs() < 1e-5);
        assert!((ln_q(-3.0) - (0.99865f32).ln()).abs() < 1e-4);
        assert!((ln_q(10.0) - (-53.231)).abs() < 0.01);
        assert!((ln_between(-1.0, 1.0) - 0.682689f32.ln()).abs() < 1e-4);
        assert!((ln_between(5.0, 6.0) - (2.8665e-7f32).ln()).abs() < 0.01);
    }

    /// Feeds keying as evidence: `pattern` of `-` (dah), `.` (dit), `_` (a lost element's
    /// time, key up but `faint` evidence), ` ` (character gap), `/` (word gap).
    fn feed(pattern: &str, lost: f32, faint: f32) -> String {
        let mut p = Params::default();
        p.lost = lost;
        let mut s = Soft::new(p);
        let u = 30;
        let mut ticks: Vec<f32> = vec![-4.0; 400];
        let mut prev_element = false;
        for c in pattern.chars() {
            let element = matches!(c, '.' | '-' | '_');
            if element && prev_element {
                ticks.extend(std::iter::repeat(-4.0).take(u));
            }
            prev_element = element;
            let (n, v) = match c {
                '.' => (u, 4.0),
                '-' => (3 * u, 4.0),
                '_' => (u, faint),
                ' ' => (3 * u, -4.0),
                _ => (7 * u, -4.0),
            };
            ticks.extend(std::iter::repeat(v).take(n));
        }
        ticks.extend(std::iter::repeat(-4.0).take(1500));
        for t in ticks {
            s.push(t);
        }
        s.chars(100).iter().map(|c| if c.alt.is_some() { c.ch.to_ascii_uppercase() } else { c.ch }).collect::<String>().trim().to_string()
    }

    #[test]
    fn lost_dit() {
        // The last character ends only when the next starts: the E after is not shown.
        assert_eq!(feed("-.-- --.- .-./--.- ... ---/.", f32::NEG_INFINITY, -4.0), "yqr qso");
        assert_eq!(feed("--_- ... ---/.", f32::NEG_INFINITY, 0.0), "mtso");
        assert_eq!(feed("--_- ... ---/.", LOST_PRIOR, 0.0), "Qso");
        // No trace of it: what was heard.
        assert_eq!(feed("--_- ... ---/.", LOST_PRIOR, -4.0), "mtso");
        assert_eq!(feed("-- - ... ---/.", LOST_PRIOR, -4.0), "mtso");
    }
}

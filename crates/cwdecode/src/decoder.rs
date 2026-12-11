//! The whole receive chain for one signal: channel, a small bank of Gaussian matched
//! filters (no ringing), levels, and the soft decoder. The filter fed to the decoder
//! follows the decoded speed: about 0.7 of a dit.

use crate::dsp::{Fir, C32};
use crate::frontend::Channel;
use crate::levels::Levels;
use crate::soft::{Params, Soft};
use crate::surround::Surround;
use crate::{CHANNEL_RATE, TICK_S};

/// Which reading is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The classic decoder (beam search over keying and timing).
    #[default]
    Classic,
    /// The neural network (a couple of seconds behind the signal).
    Neural,
    /// Both, letter by letter (see `fuse`).
    Fused,
}

/// The network's weights on the word dictionary (measured on 93 real signals: 0.174 →
/// 0.169; rare calls read right 208 → 249 with the lighter penalty and learning).
pub const NET_WORDS: crate::lexicon::WordParams = crate::lexicon::WordParams { wb: 2.0, oov: 2.0, oovc: 1.0, pb: 0.6, run: 0.0, br: 0.0, brc: 1.0, learn: 2.0 };

/// The network side of a decoder.
struct Net {
    stream: crate::net::Stream,
    search: crate::ctc::Search,
    /// Flags (`net::TX`, `net::PRESENT`) of each final frame.
    flags: Vec<u8>,
    /// The reading so far (its last characters).
    line: Vec<crate::ctc::NetChar>,
}

impl Net {
    fn new(words: Option<crate::lexicon::Words>) -> Net {
        Net { stream: Default::default(), search: crate::ctc::Search::new(words), flags: Vec::new(), line: Vec::new() }
    }

    fn run(&mut self, flush: bool) {
        let w = crate::net::weights();
        let Net { stream, search, flags, .. } = self;
        let mut any = false;
        while flush || stream.ready() {
            let n = stream.run(w, flush, |row, f| {
                search.push(row);
                flags.push(f);
            });
            any |= n > 0;
            if n == 0 || flush {
                break;
            }
        }
        if any {
            self.line = self.search.text(LINE_KEEP);
            for c in &mut self.line {
                c.tx = self.flags.get(c.frame).is_some_and(|f| f & crate::net::TX != 0);
            }
        }
    }
}

/// Characters of the network's reading kept for display and the vote.
const LINE_KEEP: usize = 20_000;

/// Matched-filter lengths, ms (noise bandwidth about 1000/ms Hz).
pub const WIDTHS_MS: [f32; 4] = [14.0, 20.0, 28.0, 40.0];

pub struct Decoder {
    /// When set, every tick's key-down evidence (log-likelihood ratio) is kept here
    /// (for the neural decoder's training data; bench only).
    pub llr_log: Option<Vec<f32>>,
    channel: Channel,
    filters: Vec<Fir>,
    levels: Vec<Levels>,
    out: Vec<C32>,
    pub soft: Soft,
    surround: Surround,
    /// On-frequency power over the last 60 ms or so, and how long a signal is still taken
    /// to be there, ticks.
    on: f32,
    present: u32,
    /// We are transmitting (set by the caller), and how many ticks the decoder still takes
    /// it to be so afterwards (the filters' delay).
    tx: bool,
    tx_hold: u32,
    /// The other station's speed when last heard clearly.
    their_unit: f32,
    active: usize,
    phase: usize,
    per_tick: usize,
    widen: u32,
    pub fade_mix: f32,
    /// Bench only: the true mark amplitude at a time (s), to measure how much a perfect
    /// mark level would give.
    pub oracle: Option<Box<dyn Fn(f64) -> f32 + Send>>,
    ticks: u64,
    mode: Mode,
    net: Option<Net>,
    lexicon: Option<std::sync::Arc<crate::lexicon::Lexicon>>,
    hand_sent: bool,
    /// Network letters below this probability are shown as guesses (neural reading).
    pub dim_below: f32,
}

/// A signal is there when the frequency is this much stronger than those beside it (7 dB)...
const PRESENT: f32 = 5.0;
/// ...and for this long afterwards.
const HOLD_S: f32 = 3.0;
/// What we send is still coming out of the filters this long after transmitting stops.
const TX_HANG_S: f32 = 0.1;

impl Decoder {
    pub fn new(rate: u32, freq_hz: f64, params: Params) -> Decoder {
        let fade = crate::knob("FADE", 0.4);
        Decoder {
            llr_log: None,
            channel: Channel::new(rate, freq_hz, 1),
            filters: WIDTHS_MS.iter().map(|&ms| Fir::gaussian(ms as f64 * CHANNEL_RATE as f64 / 1000.0)).collect(),
            levels: WIDTHS_MS
                .iter()
                .map(|_| {
                    let mut l = Levels::new();
                    l.fade_mix = fade;
                    l.mark_window_s = crate::knob("MARK_WIN", 0.8);
                    l
                })
                .collect(),
            out: vec![C32::default(); WIDTHS_MS.len()],
            soft: Soft::new(params),
            surround: Surround::new(),
            on: 0.0,
            present: 0,
            tx: false,
            tx_hold: 0,
            their_unit: 0.0,
            active: 1,
            phase: 0,
            widen: 0,
            per_tick: (TICK_S * CHANNEL_RATE as f32).round() as usize,
            fade_mix: fade,
            oracle: None,
            ticks: 0,
            mode: Mode::Classic,
            net: None,
            lexicon: None,
            hand_sent: false,
            dim_below: 0.5,
        }
    }

    /// Which reading `text_shown` gives. The network starts reading from now.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        self.net = (mode != Mode::Classic).then(|| Net::new(self.net_words()));
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The word dictionary (QSO words and calls) both decoders read by, or none. With it,
    /// the classic decoder's QSO language model is on too (as measured: 0.189 → 0.177).
    pub fn set_lexicon(&mut self, lex: Option<std::sync::Arc<crate::lexicon::Lexicon>>) {
        self.lexicon = lex;
        self.soft.words = self.lexicon.clone().map(|l| crate::lexicon::Words::new(l, crate::soft::WORD_PARAMS));
        self.soft.p.lm = if self.lexicon.is_some() { 0.4 } else { crate::knob("LM", 0.0) };
        self.soft.p.lm_key = if self.lexicon.is_some() { 4 } else { crate::knob("LM_KEY", 2.0) as usize };
        let w = self.net_words();
        if let Some(n) = &mut self.net {
            n.search.words = w;
        }
    }

    /// Hand-sent spacing: a word gap inside a known word may be a slow sender's pause
    /// (calls with stray pauses read right 347 → 361 of 576; costs about 1% on
    /// well-spaced signals, hence off by default).
    pub fn set_hand_sent(&mut self, on: bool) {
        self.hand_sent = on;
        let w = self.net_words();
        if let Some(n) = &mut self.net {
            if let (Some(a), Some(b)) = (&mut n.search.words, w) {
                a.p = b.p;
            }
        }
    }

    pub fn hand_sent(&self) -> bool {
        self.hand_sent
    }

    fn net_words(&self) -> Option<crate::lexicon::Words> {
        let mut p = NET_WORDS;
        if self.hand_sent {
            p.br = 1.0;
        }
        self.lexicon.clone().map(|l| crate::lexicon::Words::new(l, p))
    }

    /// The signal has ended (another is being copied): read the network's last seconds
    /// without waiting for what would come after them.
    pub fn finish(&mut self) {
        if let Some(n) = &mut self.net {
            n.run(true);
        }
    }

    /// Callsigns the network learned in this line.
    pub fn learned(&self) -> &[String] {
        self.net.as_ref().map_or(&[], |n| n.search.learned())
    }

    pub fn set_freq(&mut self, freq_hz: f64) {
        self.channel.set_freq(freq_hz);
    }

    /// Whether we are transmitting during the samples given to `process` next. Characters
    /// keyed then (or just after, while it is still coming through the filters) are
    /// tagged, so our own sending can be told from the other station's.
    /// Guess dits and dahs lost in fades (see `soft::Params::lost`).
    pub fn set_guess(&mut self, on: bool) {
        self.soft.p.lost = if on { crate::soft::LOST_PRIOR } else { f32::NEG_INFINITY };
    }

    pub fn set_tx(&mut self, on: bool) {
        self.tx = on;
    }

    pub fn process(&mut self, iq: &[C32]) {
        let Decoder { llr_log, channel, filters, levels, out, soft, surround, on, present, tx, tx_hold, their_unit, active, phase, per_tick, widen, oracle, ticks, net, .. } = self;
        channel.baseband(iq, |v| {
            if let Some(n) = net.as_mut() {
                let f = if soft.tx { crate::net::TX } else { 0 } | if *present > 0 { crate::net::PRESENT } else { 0 };
                n.stream.push(v, f);
            }
            for (o, f) in out.iter_mut().zip(filters.iter_mut()) {
                *o = f.push(v);
            }
            surround.push(v);
            *phase += 1;
            if *phase < *per_tick {
                return;
            }
            *phase = 0;
            *ticks += 1;
            let truth = oracle.as_ref().map_or(0.0, |f| f(*ticks as f64 * TICK_S as f64));
            // Allow for the active filter's delay too.
            *tx_hold = if *tx { ((TX_HANG_S + WIDTHS_MS[*active] / 1000.0) / TICK_S) as u32 } else { tx_hold.saturating_sub(1) };
            soft.tx = *tx || *tx_hold > 0;
            let (key, unit) = (soft.key_down(), soft.unit());
            for (l, o) in levels.iter_mut().zip(out.iter()) {
                l.tx = soft.tx;
                l.key = key;
                l.unit = unit;
                l.oracle = truth;
                l.push(o.norm());
            }
            let a = out[*active].norm();
            // On the same 20 ms filter as the spots beside it.
            soft.on = out[1].norm_sqr();
            soft.beside = surround.tick();
            *on += TICK_S / 0.06 * (soft.on - *on);
            *present = if *on > PRESENT * soft.beside { (HOLD_S / TICK_S) as u32 } else { present.saturating_sub(1) };
            // Their speed, while they clearly stand out (noise in the pauses doesn't).
            if !soft.tx && *on > PRESENT * soft.beside && soft.key_down() {
                *their_unit = soft.unit();
            }
            soft.rx_unit = if levels[*active].waiting() { *their_unit } else { 0.0 };
            soft.snr = levels[*active].snr_db();
            if crate::knob("FT_Q", 1.0) > 0.0 {
                soft.plain_llr = Some(levels[*active].llr_plain(a));
            }
            let llr = levels[*active].llr(a);
            if let Some(v) = llr_log.as_mut() {
                v.push(llr);
            }
            soft.push(llr);
            // Follow the speed with some hysteresis.
            let want = self_factor() * soft.unit() * TICK_S * 1000.0;
            let cur = WIDTHS_MS[*active];
            let acq = crate::knob("ACQ", 1.0) as usize;
            if acq < WIDTHS_MS.len() && soft.in_pause() {
                // Nothing being sent: wait with a narrow filter, so a fast sender's first
                // dits are not smeared while the speed is learned.
                *active = acq.min(*active);
            } else if want > cur * 1.25 && *active + 1 < WIDTHS_MS.len() {
                // Widen only once the slower speed has held for a while: a wider filter
                // smears fast dits, which then look slower still.
                *widen += 1;
                if *widen as f32 >= crate::knob("WIDEN_S", 1.5) / TICK_S {
                    *active += 1;
                    *widen = 0;
                }
            } else {
                *widen = 0;
                if want < cur * 0.8 && *active > 0 {
                    *active -= 1;
                }
            }
        });
        if let Some(n) = &mut self.net {
            n.run(false);
        }
    }

    pub fn text(&self) -> String {
        if crate::knob("RAW", 0.0) > 0.0 {
            return self.soft.text_above(squelch());
        }
        let line = self.text_shown(usize::MAX);
        crate::present::lost_elements(&line, &|_| false).into_iter().map(|(c, _)| c).collect()
    }

    /// The last `max` characters with their confidence.
    /// Squelched: bursts that look like noise are left out (see `present::squelch`).
    pub fn text_q(&self, max: usize) -> Vec<(char, f32)> {
        self.text_shown(max).into_iter().map(|(c, s)| (c, s.q)).collect()
    }

    /// `text_q`, with whether each character was keyed while we were transmitting.
    pub fn text_shown(&self, max: usize) -> Vec<(char, crate::present::Shown)> {
        match (&self.net, self.mode) {
            (Some(n), Mode::Neural) => {
                let v = crate::fuse::net_only(&n.line, self.dim_below);
                v[v.len().saturating_sub(max)..].to_vec()
            }
            (Some(n), Mode::Fused) => {
                let c = self.classic_shown(max.saturating_add(100));
                let k = n.line.len().saturating_sub(max.saturating_add(100));
                let v = crate::fuse::vote(&c, &n.line[k..], crate::fuse::NET_SURE);
                v[v.len().saturating_sub(max)..].to_vec()
            }
            _ => self.classic_shown(max),
        }
    }

    /// The classic decoder's text (see `text_shown`).
    pub fn classic_shown(&self, max: usize) -> Vec<(char, crate::present::Shown)> {
        let v = crate::present::squelch(&self.soft.chars(max.saturating_add(100)), self.soft.pending_tx().filter(|_| self.signal()));
        let n = v.len().saturating_sub(max);
        v[n..].to_vec()
    }

    /// Everything the soft decoder read, noise included (no squelch), for analysis.
    pub fn raw_text(&self) -> String {
        self.soft.text()
    }

    /// A signal stands out from the frequencies beside it, or did within the last seconds.
    pub fn signal(&self) -> bool {
        self.present > 0
    }

    /// Words per minute of the best hypothesis.
    pub fn wpm(&self) -> f32 {
        1.2 / (self.soft.unit() * TICK_S)
    }

    /// Mark SNR in the active filter, dB.
    pub fn snr_db(&self) -> f32 {
        self.levels[self.active].snr_db()
    }

    /// For tracing: noise σ and mark level of the active filter, its output, and the
    /// best hypothesis' key state.
    pub fn trace(&self) -> (f32, f32, f32, bool) {
        let l = &self.levels[self.active];
        let m = if l.fade_mark() > 0.0 { l.fade_mark() } else { l.mark() };
        (l.sigma(), m, self.out[self.active].norm(), self.soft.key_down())
    }

    /// For tracing: noise σ, the plain mark level, the fade tracker's, the active
    /// filter's output and its evidence.
    pub fn trace_levels(&self) -> (f32, f32, f32, f32, f32) {
        let l = &self.levels[self.active];
        let a = self.out[self.active].norm();
        (l.sigma(), l.mark(), l.fade_mark(), a, l.llr(a))
    }

    pub fn filter_ms(&self) -> f32 {
        WIDTHS_MS[self.active]
    }
}

fn self_factor() -> f32 {
    crate::knob("BANK_FACTOR", 0.5)
}

fn squelch() -> f32 {
    crate::knob("SQUELCH", f32::NEG_INFINITY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gen::{self, Signal};

    fn run(amp: f64, snr: f64) -> Decoder {
        let mut s = Signal::new("CQ CQ DE YB1JCD YB1JCD K", 20.0, 300.0);
        s.amp *= amp;
        let iq = gen::render(&[s], 12000, snr, 5);
        let mut d = Decoder::new(12000, 300.0, Default::default());
        d.process(&iq);
        d
    }

    #[test]
    fn noise_is_not_a_signal() {
        let d = run(0.0, 6.0);
        assert!(!d.signal());
        assert_eq!(d.text().trim(), "");
    }

    /// Our own sending, then the other station a moment after we stop: what we sent is
    /// tagged, theirs isn't, and the two don't run together.
    fn own_and_theirs(gap_s: f64) -> (String, String, String) {
        let rate = 12000;
        let mut ours = Signal::new("tnx 5nn tu", 25.0, 300.0);
        ours.start_s = 0.5;
        let (keyed, _) = gen::keying(&ours.text, &ours.fist, ours.start_s, &mut gen::Rng::new(1));
        let tx_end = keyed.last().unwrap().1 + 0.01;
        let mut theirs = Signal::new("r gm ur 579 579", 22.0, 300.0);
        theirs.start_s = tx_end + gap_s;
        let iq = gen::render(&[ours, theirs], rate, 15.0, 7);
        let mut d = Decoder::new(rate, 300.0, Default::default());
        // Frames as they come from the radio, each stamped with TX as it arrives.
        for (k, chunk) in iq.chunks(512).enumerate() {
            let arrived = ((k + 1) * 512) as f64 / rate as f64;
            d.set_tx((0.4..tx_end).contains(&arrived));
            d.process(chunk);
        }
        let v = d.text_shown(usize::MAX);
        let pick = |tx: bool| v.iter().map(|(c, s)| if s.tx == tx { *c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        (pick(true), pick(false), v.iter().map(|c| c.0).collect())
    }

    #[test]
    fn own_sending_is_tagged() {
        for gap in [0.25, 0.6] {
            let (mine, theirs, all) = own_and_theirs(gap);
            assert_eq!(mine, "tnx 5nn tu", "gap {gap}: {all:?}");
            assert_eq!(theirs, "r gm ur 579 579", "gap {gap}: {all:?}");
            assert!(all.contains("tu r gm"), "gap {gap}: {all:?}");
        }
    }

    /// They call CQ, we answer much louder than they come in (as a TX monitor may be), and
    /// they come back: the reply starts at their level, not ours, so its R isn't lost.
    #[test]
    fn reply_after_loud_sending() {
        let rate = 12000;
        let mut cq = Signal::new("cq de jf3bfs k", 20.0, 300.0);
        cq.start_s = 0.5;
        let (_, cq_end) = gen::keying(&cq.text, &cq.fist, cq.start_s, &mut gen::Rng::new(1));
        let mut ours = Signal::new("jf3bfs de 9v1zv 5nn k", 24.0, 300.0);
        ours.start_s = cq_end + 1.0;
        ours.amp = 10.0;
        let (keyed, _) = gen::keying(&ours.text, &ours.fist, ours.start_s, &mut gen::Rng::new(1));
        let (tx_start, tx_end) = (ours.start_s - 0.1, keyed.last().unwrap().1 + 0.01);
        let mut theirs = Signal::new("r 9v1zv de jf3bfs k", 20.0, 300.0);
        theirs.start_s = tx_end + 0.3;
        let iq = gen::render(&[cq, ours, theirs], rate, 8.0, 7);
        let mut d = Decoder::new(rate, 300.0, Default::default());
        for (k, chunk) in iq.chunks(512).enumerate() {
            let arrived = ((k + 1) * 512) as f64 / rate as f64;
            d.set_tx((tx_start..tx_end).contains(&arrived));
            d.process(chunk);
        }
        let v = d.text_shown(usize::MAX);
        let after = v.iter().rposition(|c| c.1.tx).unwrap() + 1;
        let reply: String = v[after..].iter().map(|c| c.0).collect();
        assert!(reply.trim_start().starts_with("r 9v1zv de"), "{reply:?}");
    }

    #[test]
    fn weak_signal_is_shown() {
        let d = run(1.0, 2.0);
        assert!(d.signal());
        assert!(d.text().contains("yb1jcd"), "{}", d.text());
    }
}

//! Audio to pictures.
//!
//! Waits for a VIS header, then for each line looks for the sync pulse near where the
//! lines so far say it should be, and fits a straight line through the sync times (line
//! period and start). Pixels are read using the fit, so a sender whose clock runs fast or
//! slow still gives a straight picture; when the fit moves, the rows already shown are
//! redrawn.

use crate::demod::{Demod, C, CENTER_HZ};
use crate::modes::{self, Family, Mode, Seg};
use crate::picture::{Picture, Planes};
use crate::vis::{Vis, VisDetector};
use crate::tone::ToneEnergy;
use crate::SYNC_HZ;

#[derive(Debug)]
pub enum Event {
    /// A header was decoded and a picture begins.
    Started { mode: &'static Mode, offset_hz: f32 },
    /// More rows are in (or rows were redrawn); see [`Decoder::picture`].
    Progress,
    /// The picture is complete, or was cut short.
    Finished(Picture),
}

/// Steps kept while idle, s (the header is checked back to about 0.6 s).
const IDLE_KEEP_S: f32 = 1.5;
/// Sync search: ± this around the predicted time until a few syncs are in, s.
const WIDE_S: f32 = 0.015;
const NARROW_S: f32 = 0.006;
/// A sync further than this from the fit is not used for it, s.
const OUTLIER_S: f64 = 0.002;
/// Sync pulse score (share of the power on 1200 Hz over the pulse, less after it) needed
/// to accept a sync pulse, plus SYNC_NOISE / pulse length in samples (noise alone scores
/// higher over short pulses).
const SYNC_MIN: f32 = 0.05;
const SYNC_NOISE: f32 = 15.0;
/// Lines in a row without a sync before the picture is given up (unless the syncs are
/// still there taken together: see PRESENCE_*).
const LOST_LINES: usize = 12;
/// Lines whose sync likeness is averaged to tell a weak picture from none, and the mean
/// needed (noise alone averages about 0; clean syncs 1).
const PRESENCE_LINES: usize = 16;
const PRESENCE_MIN: f32 = 0.06;
/// Below this share of syncs found, the timing comes from folding all of them together,
/// redone every FOLD_EVERY lines; a fold is used if its peak stands FOLD_CLEAR standard
/// deviations clear.
const FOLD_BELOW: f32 = 0.6;
const FOLD_EVERY: usize = 12;
const FOLD_CLEAR: f32 = 6.0;
/// Steps per second error the fit may assume, relative.
const MAX_CLOCK: f64 = 0.02;
/// After two lines in a row without a sync where one was expected, search ± this much
/// (at most a third of a line), in case the recording skipped or repeated a bit, s.
const JUMP_S: f64 = 0.05;
/// Syncs on this many lines in a row, all off the fit by the same amount (within
/// JUMP_AGREE_S), are taken as a jump in the timing from the first of them on.
const JUMP_LINES: usize = 3;
const JUMP_AGREE_S: f64 = 0.001;

/// Timing shift of line `n` from the jumps before it (steps).
fn jump_at(jumps: &[(usize, f64)], n: usize) -> f64 {
    jumps.iter().filter(|j| j.0 <= n).map(|j| j.1).sum()
}

struct Rx {
    mode: &'static Mode,
    planes: Planes,
    pic: Picture,
    offset: f32,
    /// Absolute step of line 0's start, from the header.
    anchor: f64,
    /// Nominal steps per line.
    b0: f64,
    /// Steps per line the fit is pulled towards (b0 live; the whole-buffer estimate offline).
    prior_b: f64,
    /// Decoding a recording after the fact: the timing is already known roughly from the
    /// whole buffer, so no wide searches, jumps or giving up on a run of missed syncs.
    offline: bool,
    /// Sync start of each line processed (absolute step), if found.
    syncs: Vec<Option<f64>>,
    /// Line n starts at a + b n + jump_at(jumps, n).
    a: f64,
    b: f64,
    /// Steps in the timing (a recording that skipped or repeated audio): from line .0 on,
    /// lines start .1 steps later.
    jumps: Vec<(usize, f64)>,
    /// Robot 36: chroma separators say even lines carry B-Y (votes > 0).
    flip_votes: i32,
    missed_run: usize,
    /// How much each line's sync, where the fit puts it, looks like one (soft: weak
    /// signals still average up over lines when no single sync can be picked out).
    presence: Vec<f32>,
    /// Timing from folding all the sync pulses so far (line 0 start, line length), used
    /// when too few single syncs are found, and the line count when it was last done.
    fold: Option<(f64, f64)>,
    last_fold: usize,
    /// Fit used for each processed line when it was drawn.
    drawn: (f64, f64),
}

impl Rx {
    /// The sync pulses are still coming, judged over the last few lines together: true
    /// even when the signal is too weak to pick out any one of them.
    fn still_there(&self) -> bool {
        let n = PRESENCE_LINES.min(self.presence.len());
        if n < 4 {
            return true;
        }
        let mean = self.presence[self.presence.len() - n..].iter().sum::<f32>() / n as f32;
        mean > PRESENCE_MIN
    }
}

pub struct Decoder {
    demod: Demod,
    pub rate: f32,
    scale: f32,
    vis: VisDetector,
    steps: Vec<C>,
    /// The filtered samples the steps came from (same index), for finding sync pulses.
    zs: Vec<C>,
    /// Absolute index of steps[0].
    base: u64,
    rx: Option<Rx>,
    fresh: Vec<C>,
    last: Vec<C>,
    last_z: Vec<C>,
    /// Decode every picture in this mode (else the VIS header picks it). A forced mode
    /// also starts a picture without a header, from a run of regular sync pulses.
    forced: Option<&'static Mode>,
    /// Sync hunt (forced mode, no picture): next line-long stretch to search, and the
    /// syncs found in the stretches before it.
    hunt_next: f64,
    hunt: Vec<f64>,
    last_raw: Option<Raw>,
}

impl Decoder {
    pub fn new(audio_rate: u32) -> Decoder {
        let mut demod = Demod::new(audio_rate);
        demod.z_out = Some(Vec::new());
        let rate = demod.rate;
        let scale = demod.scale();
        Decoder { demod, rate, scale, vis: VisDetector::new(rate, scale), steps: Vec::new(), zs: Vec::new(), base: 0, rx: None, fresh: Vec::new(), last: Vec::new(), last_z: Vec::new(), forced: None, hunt_next: 0.0, hunt: Vec::new(), last_raw: None }
    }

    /// Force a mode (None: automatic, from the VIS header).
    pub fn set_mode(&mut self, mode: Option<&'static Mode>) {
        self.forced = mode;
        self.hunt.clear();
        self.hunt_next = self.end() as f64;
    }

    pub fn mode(&self) -> Option<&'static Mode> {
        self.forced
    }

    pub fn audio_rate(&self) -> u32 {
        self.demod.in_rate
    }

    /// The demodulator's output for the audio of the last [`Decoder::feed`].
    pub fn last_steps(&self) -> &[C] {
        &self.last
    }

    /// Radians of summed step angle to Hz (see [`Demod::scale`]).
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The filtered samples behind [`Decoder::last_steps`].
    pub fn last_z(&self) -> &[C] {
        &self.last_z
    }

    /// The picture coming in, if any.
    pub fn picture(&self) -> Option<&Picture> {
        self.rx.as_ref().map(|r| &r.pic)
    }

    pub fn receiving(&self) -> bool {
        self.rx.is_some()
    }

    /// Stop the picture coming in (returned as cut short).
    pub fn abort(&mut self) -> Option<Picture> {
        self.finalize();
        self.rx.take().map(|mut r| {
            r.pic.cut_short = true;
            r.pic
        })
    }

    fn end(&self) -> u64 {
        self.base + self.steps.len() as u64
    }

    fn slice(&self, a: f64, b: f64) -> &[C] {
        let lo = (a.round() as i64 - self.base as i64).max(0) as usize;
        let hi = ((b.round() as i64 - self.base as i64).max(0) as usize).min(self.steps.len());
        if lo >= hi {
            &[]
        } else {
            &self.steps[lo..hi]
        }
    }

    fn freq(&self, a: f64, b: f64, offset: f32) -> Option<f32> {
        crate::demod::freq(self.slice(a, b), self.scale).map(|f| f - offset)
    }

    pub fn feed(&mut self, audio: &[f32]) -> Vec<Event> {
        let mut ev = Vec::new();
        self.fresh.clear();
        let mut fresh = std::mem::take(&mut self.fresh);
        self.demod.feed(audio, &mut fresh);
        let z = self.demod.z_out.replace(Vec::new()).unwrap_or_default();
        self.steps.extend_from_slice(&fresh);
        self.zs.extend_from_slice(&z);
        if !audio.is_empty() {
            self.last.clear();
            self.last.extend_from_slice(&fresh);
            self.last_z.clear();
            self.last_z.extend_from_slice(&z);
        }
        let heard = self.vis.feed(&fresh, &z);
        if let Some(zo) = &mut self.demod.z_out {
            // Hand the buffer back for reuse.
            *zo = z;
            zo.clear();
        }
        if let Some(v) = heard {
            // A header in the middle of a picture is believed only once that picture has
            // faded (picture content can look like a header).
            let busy_ok = self.rx.as_ref().is_none_or(|r| r.syncs.last().is_some_and(|s| s.is_none()) && !r.still_there());
            if busy_ok {
                if let Some(mut old) = self.rx.take() {
                    old.pic.cut_short = true;
                    ev.push(Event::Finished(old.pic));
                }
                self.start(v);
                let r = self.rx.as_ref().unwrap();
                ev.push(Event::Started { mode: r.mode, offset_hz: r.offset });
            }
        }
        self.fresh = fresh;
        if self.rx.is_some() {
            let mut progressed = false;
            while self.rx.is_some() {
                match self.next_line() {
                    Some(true) => progressed = true,
                    Some(false) => {
                        let r = self.rx.take().unwrap();
                        self.hunt.clear();
                        self.hunt_next = (r.a + r.b * r.syncs.len() as f64).min(self.end() as f64);
                        ev.push(Event::Finished(r.pic));
                        break;
                    }
                    None => break,
                }
            }
            if progressed {
                ev.push(Event::Progress);
            }
        }
        if self.rx.is_none() {
            if let Some(e) = self.hunt_syncs() {
                ev.push(e);
                ev.extend(self.feed(&[]));
                return ev;
            }
        }
        // Drop old steps.
        let keep_from = match (&self.rx, self.forced) {
            (Some(r), _) => (r.anchor - self.rate as f64).max(0.0) as u64,
            (None, None) => self.end().saturating_sub((IDLE_KEEP_S * self.rate) as u64),
            (None, Some(m)) => {
                let back = (self.hunt_next - 3.5 * m.line_s() * self.rate as f64).max(0.0) as u64;
                self.end().saturating_sub((IDLE_KEEP_S * self.rate) as u64).min(back)
            }
        };
        if keep_from > self.base + 4 * self.rate as u64 || (self.rx.is_none() && keep_from > self.base + self.rate as u64) {
            let n = (keep_from - self.base) as usize;
            self.steps.drain(..n.min(self.steps.len()));
            self.zs.drain(..n.min(self.zs.len()));
            self.base = keep_from;
        }
        ev
    }

    /// Exact end of the header: the leader-to-start-bit edge, found on the steps as the
    /// time that best splits 40 ms of leader (1900 Hz) from the 30 ms start bit (1200 Hz)
    /// after it, which holds up in noise far better than one frequency crossing.
    fn refine(&self, v: &Vis) -> f64 {
        let rate = self.rate as f64;
        let coarse_end = self.vis.bin_start(v.end_ms) as f64;
        let edge0 = coarse_end - 0.300 * rate;
        let rot = |hz: f32| -> C {
            let a = 2.0 * std::f32::consts::PI * (hz + v.offset_hz - CENTER_HZ) / self.scale;
            C { re: a.cos(), im: -a.sin() }
        };
        let (r_lead, r_start) = (rot(1900.0), rot(1200.0));
        let proj = |s: C, r: C| s.re * r.re - s.im * r.im;
        let (before, after) = ((0.040 * rate).round() as i64, (0.028 * rate).round() as i64);
        let reach = (0.012 * rate).round() as i64;
        let lo = edge0.round() as i64 - reach - before;
        let hi = edge0.round() as i64 + reach + after;
        let first = self.base as i64;
        if lo < first || hi > self.end() as i64 {
            return coarse_end;
        }
        // Prefix sums of the steps projected on each tone.
        let mut pl = vec![0.0f64; (hi - lo + 1) as usize];
        let mut ps = pl.clone();
        for k in 0..(hi - lo) as usize {
            let c = self.steps[(lo - first) as usize + k];
            pl[k + 1] = pl[k] + proj(c, r_lead) as f64;
            ps[k + 1] = ps[k] + proj(c, r_start) as f64;
        }
        let (mut best, mut at) = (f64::MIN, edge0);
        for t in (edge0.round() as i64 - reach)..=(edge0.round() as i64 + reach) {
            let k = (t - lo) as usize;
            let v = (pl[k] - pl[k - before as usize]) + (ps[k + after as usize] - ps[k]);
            if v > best {
                best = v;
                at = t as f64;
            }
        }
        at + 0.300 * rate
    }

    /// Forced mode, no picture: look for a sync pulse in each line-long stretch; three in a
    /// row a line apart start a picture at the first of them.
    fn hunt_syncs(&mut self) -> Option<Event> {
        let m = self.forced?;
        let rate = self.rate as f64;
        let b0 = m.line_s() * rate;
        let (sync_at, sync_len) = m.sync();
        self.hunt_next = self.hunt_next.max(self.base as f64 + rate * 0.002);
        while (self.end() as f64) >= self.hunt_next + b0 + 2.0 * sync_len * rate + 0.002 * rate {
            match self.find_sync(self.hunt_next, self.hunt_next + b0, sync_len * rate, 0.0) {
                Some(s) => self.hunt.push(s),
                None => self.hunt.clear(),
            }
            self.hunt_next += b0;
            if self.hunt.len() > 3 {
                self.hunt.remove(0);
            }
            let tol = 0.002 * rate + MAX_CLOCK * b0 * 0.25;
            if self.hunt.len() == 3 && self.hunt.windows(2).all(|w| (w[1] - w[0] - b0).abs() < tol) {
                let anchor = self.hunt[0] - sync_at * rate;
                self.hunt.clear();
                self.begin(m, anchor, 0.0);
                return Some(Event::Started { mode: m, offset_hz: 0.0 });
            }
        }
        None
    }

    fn start(&mut self, v: Vis) {
        let mode = self.forced.unwrap_or_else(|| modes::by_vis(v.code).expect("detector only reports known codes"));
        let end = self.refine(&v);
        let anchor = end + mode.preamble_s() * self.rate as f64;
        self.begin(mode, anchor, v.offset_hz);
    }

    fn begin(&mut self, mode: &'static Mode, anchor: f64, offset_hz: f32) {
        let rate = self.rate as f64;
        let b0 = mode.line_s() * rate;
        let mut pic = Picture::new(mode);
        pic.offset_hz = offset_hz;
        self.rx = Some(Rx {
            mode,
            planes: Planes::with_steps(mode, self.scale, offset_hz),
            pic,
            offset: offset_hz,
            anchor,
            b0,
            prior_b: b0,
            offline: false,
            syncs: Vec::new(),
            a: anchor,
            b: b0,
            jumps: Vec::new(),
            flip_votes: 0,
            missed_run: 0,
            presence: Vec::new(),
            fold: None,
            last_fold: 0,
            drawn: (anchor, b0),
        });
    }

    /// Process the next line if its audio is in. Some(true): a line was done; Some(false):
    /// the picture is finished; None: waiting for audio.
    fn next_line(&mut self) -> Option<bool> {
        let rate = self.rate as f64;
        let r = self.rx.as_ref()?;
        let n = r.syncs.len();
        if n >= r.mode.lines() {
            self.finalize();
            return Some(false);
        }
        let (sync_at, sync_len) = r.mode.sync();
        let frac = sync_at / r.mode.line_s();
        let found = r.syncs.iter().filter(|s| s.is_some()).count();
        let off_run = self.off_run();
        let w = if r.offline {
            NARROW_S * rate as f32
        } else if found < 4 {
            WIDE_S * rate as f32
        } else if off_run >= 2 {
            (JUMP_S * rate).min(r.b / 3.0) as f32
        } else {
            NARROW_S * rate as f32
        } as f64;
        let j = jump_at(&r.jumps, n);
        let pred = r.a + r.b * (n as f64 + frac) + j;
        let line_end = r.a + r.b * (n as f64 + 1.0) + j;
        let need = (pred + w + 2.0 * sync_len * rate + 0.002 * rate).max(line_end + 0.002 * rate);
        if (self.end() as f64) < need {
            return None;
        }
        let sync = self.find_sync(pred - w, pred + w, sync_len * rate, r.offset);
        let ms = 0.001 * rate;
        let (_, presence) = self.best_sync(pred - ms, pred + ms, sync_len * rate, r.offset);
        let r = self.rx.as_mut().unwrap();
        r.syncs.push(sync);
        r.presence.push(presence);
        if sync.is_some() {
            r.missed_run = 0;
        } else {
            r.missed_run += 1;
        }
        self.fit();
        let r = self.rx.as_ref().unwrap();
        // Syncs found but off the fit, line after line: the fit has gone wrong (an early
        // false sync can tilt it), so take the timing from all the syncs at once.
        let thr = OUTLIER_S * rate;
        let recent: Vec<f64> = self.residuals().into_iter().rev().take(8).flatten().collect();
        let astray = recent.iter().filter(|v| v.abs() > thr).count() >= 4;
        let since = n + 1 - r.last_fold;
        if !r.offline && n + 1 >= FOLD_EVERY && ((since >= FOLD_EVERY && r.pic.sync_ok < FOLD_BELOW) || (astray && since >= 4)) {
            self.refold();
            self.fit();
        }
        if !self.rx.as_ref().unwrap().offline && self.check_jump().is_some() {
            self.fit();
            // Have draw() redraw every line with the new timing.
            self.rx.as_mut().unwrap().drawn.0 = f64::INFINITY;
        }
        self.draw(n);
        let r = self.rx.as_mut().unwrap();
        if r.missed_run >= LOST_LINES && !r.offline && !r.still_there() {
            r.pic.cut_short = true;
            // The rows since the last sync are noise.
            let keep = n + 1 - LOST_LINES;
            r.pic.rows = r.pic.rows.min(r.mode.rows(keep.max(1) - 1, modes::Chan::Y).end);
            self.finalize();
            return Some(false);
        }
        Some(true)
    }

    /// Start of the best sync pulse whose start lies in [lo, hi], if one stands out.
    fn find_sync(&self, lo: f64, hi: f64, len: f64, offset: f32) -> Option<f64> {
        let (at, score) = self.best_sync(lo, hi, len, offset);
        // Noise alone peaks higher in a short window.
        (score > SYNC_MIN + SYNC_NOISE / len.max(1.0) as f32).then_some(at)
    }

    /// Start of the best sync pulse whose start lies in [lo, hi], and how much it looks
    /// like one (1: clean sync pulse; about 0 in noise).
    fn best_sync(&self, lo: f64, hi: f64, len: f64, offset: f32) -> (f64, f32) {
        let (lo, hi, len) = (lo.round() as i64, hi.round() as i64, len.round().max(1.0) as usize);
        let base = self.base as i64;
        let (from, to) = ((lo - base).max(0) as usize, ((hi - base).max(0) as usize + 2 * len + 1).min(self.zs.len()));
        if to <= from + 2 * len {
            return (lo as f64, 0.0);
        }
        let te = ToneEnergy::new(&self.zs[from..to], SYNC_HZ + offset, self.rate);
        let span = (hi - base).max(0) as usize - from;
        let (mut best, mut best_i) = (f32::MIN, 0usize);
        let mut scores = Vec::with_capacity(span + 1);
        for i in 0..=span.min(te.len().saturating_sub(2 * len)) {
            let v = te.pulse(i, len);
            scores.push(v);
            if v > best {
                best = v;
                best_i = i;
            }
        }
        if scores.is_empty() {
            return (lo as f64, 0.0);
        }
        // Centre of the plateau of equally good starts.
        let mut j = best_i;
        while j + 1 < scores.len() && (scores[j + 1] - best).abs() < 1e-4 {
            j += 1;
        }
        ((base + from as i64) as f64 + (best_i + j) as f64 / 2.0, best)
    }

    /// Fold the picture's sync pulses so far for the timing (see [`crate::record::fold_timing`]).
    fn refold(&mut self) {
        let r = self.rx.as_ref().unwrap();
        let got = crate::record::fold_timing(&self.zs, self.base as f64, self.rate, r.mode, r.offset, r.a, r.b);
        let r = self.rx.as_mut().unwrap();
        r.last_fold = r.syncs.len();
        if let Some((a, b, clear)) = got {
            if clear >= FOLD_CLEAR && (b / r.b0 - 1.0).abs() < MAX_CLOCK {
                r.fold = Some((a, b));
                r.a = a;
                r.b = b;
                r.pic.clock_ppm = ((b / r.b0 - 1.0) * 1e6) as f32;
                r.drawn.0 = f64::INFINITY;
            }
        }
    }

    /// Each processed line's sync time less where the fit puts it (steps), if found.
    fn residuals(&self) -> Vec<Option<f64>> {
        let r = self.rx.as_ref().unwrap();
        let frac = r.mode.sync().0 / r.mode.line_s();
        r.syncs
            .iter()
            .enumerate()
            .map(|(i, s)| s.map(|s| s - (r.a + r.b * (i as f64 + frac) + jump_at(&r.jumps, i))))
            .collect()
    }

    /// Lines at the end without a sync on the fit.
    fn off_run(&self) -> usize {
        let thr = OUTLIER_S * self.rate as f64;
        self.residuals().iter().rev().take_while(|r| r.is_none_or(|r| r.abs() > thr)).count()
    }

    /// If the last few syncs all sit off the fit by the same amount, the recording has
    /// jumped: note it, and return the first line it applies to.
    fn check_jump(&mut self) -> Option<usize> {
        let rate = self.rate as f64;
        let res = self.residuals();
        let n = res.len();
        if n < JUMP_LINES + 4 {
            return None;
        }
        let last: Vec<f64> = res[n - JUMP_LINES..].iter().copied().collect::<Option<Vec<f64>>>()?;
        let (lo, hi) = last.iter().fold((f64::MAX, f64::MIN), |(l, h), &v| (l.min(v), h.max(v)));
        let mean = last.iter().sum::<f64>() / last.len() as f64;
        if mean.abs() <= OUTLIER_S * rate || hi - lo > JUMP_AGREE_S * rate {
            return None;
        }
        // Syncs found at the very edge of the search are the search's edge, not a jump.
        let r = self.rx.as_ref().unwrap();
        let reach = (JUMP_S * rate).min(r.b / 3.0) - 0.001 * rate;
        if lo.abs().max(hi.abs()) > reach {
            return None;
        }
        // The jump starts after the last line that still sat on the fit.
        let thr = OUTLIER_S * rate;
        let mut from = n - JUMP_LINES;
        while from > 0 && res[from - 1].is_none_or(|r| (r - mean).abs() < thr) && res[from - 1].is_none_or(|r| r.abs() > thr) {
            from -= 1;
        }
        self.rx.as_mut().unwrap().jumps.push((from, mean));
        Some(from)
    }

    /// Refit the line timing to the syncs found so far.
    fn fit(&mut self) {
        let rate = self.rate as f64;
        let r = self.rx.as_mut().unwrap();
        let frac = r.mode.sync().0 / r.mode.line_s();
        let sigma_t = 0.0003 * rate;
        // Offline the period was measured over the whole recording: hold it close.
        let sigma_b = if r.offline { 2e-5 } else { 2e-3 } * r.b0;
        let lambda = (sigma_t / sigma_b).powi(2);
        let pts: Vec<(f64, f64)> = std::iter::once((0.0, r.anchor))
            .chain(r.syncs.iter().enumerate().filter_map(|(i, s)| s.map(|s| (i as f64 + frac, s - jump_at(&r.jumps, i)))))
            .collect();
        let (mut a, mut b) = (r.a, r.b);
        let thr = OUTLIER_S * rate;
        for _ in 0..3 {
            // Weighted least squares, centred on the anchor, with a pull towards b0.
            let (mut sw, mut sx, mut sxx, mut sy, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for &(x, y) in &pts {
                if (y - (a + b * x)).abs() > thr {
                    continue;
                }
                let y = y - r.anchor;
                sw += 1.0;
                sx += x;
                sxx += x * x;
                sy += y;
                sxy += x * y;
            }
            if sw < 1.0 {
                break;
            }
            let (m11, m12, m22) = (sw, sx, sxx + lambda);
            let (v1, v2) = (sy, sxy + lambda * r.prior_b);
            let det = m11 * m22 - m12 * m12;
            if det.abs() < 1e-9 {
                break;
            }
            let na = (v1 * m22 - m12 * v2) / det + r.anchor;
            let nb = ((m11 * v2 - m12 * v1) / det).clamp(r.b0 * (1.0 - MAX_CLOCK), r.b0 * (1.0 + MAX_CLOCK));
            a = na;
            b = nb;
        }
        r.a = a;
        r.b = b;
        let found = r.syncs.iter().filter(|s| s.is_some()).count();
        r.pic.sync_ok = found as f32 / r.syncs.len().max(1) as f32;
        // Too few syncs to fit: the whole-frame fold says where the lines are.
        if let Some((fa, fb)) = r.fold {
            if r.pic.sync_ok < FOLD_BELOW {
                r.a = fa;
                r.b = fb;
            }
        }
        r.pic.clock_ppm = ((r.b / r.b0 - 1.0) * 1e6) as f32;
    }

    /// The picture is complete: one fit of the sync times over the whole frame (outliers
    /// left out), and every line redrawn with it, so all lines share the same timing.
    fn finalize(&mut self) {
        let Some(r) = self.rx.as_ref() else { return };
        let n = r.syncs.len();
        if n == 0 {
            return;
        }
        self.fit();
        if !self.rx.as_ref().unwrap().offline && self.rx.as_ref().unwrap().pic.sync_ok < FOLD_BELOW {
            self.refold();
        }
        for i in 0..n {
            self.draw_line(i);
        }
        let end = self.end();
        let r = self.rx.as_mut().unwrap();
        r.drawn = (r.a, r.b);
        let rows = r.pic.rows.min(r.pic.height);
        r.pic.noise = r.planes.noise(0..rows);
        let (luma_r, color_r) = crate::picture::smoothing(r.pic.noise, 1.0);
        r.planes.denoise(0..rows, luma_r, color_r);
        r.planes.to_rgb(0..rows, &mut r.pic.px);
        let from = ((r.a - self.rate as f64).max(self.base as f64) as u64).min(end);
        let k = (from - self.base) as usize;
        self.last_raw = Some(Raw {
            steps: self.steps[k..].to_vec(),
            base: from,
            scale: self.scale,
            lag: self.demod.lag,
            a: r.a,
            b: r.b,
            jumps: r.jumps.clone(),
            lines: n,
            offset: r.offset,
            flip: r.mode.family == Family::Robot36 && r.flip_votes > 0,
            pic: r.pic.clone(),
        });
    }

    /// Decode a picture from steps already recorded, with line 0 starting at `a` and
    /// `b` steps per line as estimated from the whole recording (see [`crate::record`]).
    pub(crate) fn offline(audio_rate: u32, steps: Vec<C>, z: Vec<C>, mode: &'static Mode, a: f64, b: f64, offset_hz: f32) -> Option<(Picture, Raw)> {
        let mut d = Decoder::new(audio_rate);
        d.steps = steps;
        d.zs = z;
        d.begin(mode, a, offset_hz);
        let r = d.rx.as_mut().unwrap();
        r.offline = true;
        r.prior_b = b;
        r.b = b;
        r.drawn = (a, b);
        loop {
            match d.next_line() {
                Some(true) => {}
                Some(false) => break,
                None => {
                    // The recording ends before the picture does.
                    d.rx.as_mut().unwrap().pic.cut_short = true;
                    d.finalize();
                    break;
                }
            }
        }
        let pic = d.rx.take()?.pic;
        let mut raw = d.last_raw.take()?;
        raw.pic = pic.clone();
        Some((pic, raw))
    }

    /// What the last finished picture was decoded from (see [`Raw::render`]).
    pub fn take_raw(&mut self) -> Option<Raw> {
        self.last_raw.take()
    }

    /// Draw line `n`; if the fit has moved enough to matter, redraw the earlier ones too.
    fn draw(&mut self, n: usize) {
        let r = self.rx.as_ref().unwrap();
        let min_px = r.mode.scan_s / r.mode.width as f64 * self.rate as f64;
        let (da, db) = (r.a - r.drawn.0, r.b - r.drawn.1);
        let moved = (0..=n).map(|i| (da + db * i as f64).abs()).fold(0.0, f64::max);
        let from = if moved > 0.25 * min_px { 0 } else { n };
        // Robot 36: which chroma the even lines carry, from the separator tones.
        if r.mode.family == Family::Robot36 {
            let segs = r.mode.segs(n);
            let mut t = 0.0;
            for s in &segs[..3] {
                t += s.secs();
            }
            let k = r.b / r.mode.line_s();
            let st = r.a + r.b * n as f64 + jump_at(&r.jumps, n) + t * k;
            if let Some(f) = self.freq(st + 0.001 * k, st + 0.0035 * k, r.offset) {
                let even_says_cb = (f > 1900.0) == (n % 2 == 0);
                self.rx.as_mut().unwrap().flip_votes += if even_says_cb { 1 } else { -1 };
            }
        }
        for i in from..=n {
            self.draw_line(i);
        }
        let r = self.rx.as_mut().unwrap();
        r.drawn = (r.a, r.b);
        let rows_end = r.mode.rows(n, modes::Chan::Y2).end.max(r.mode.rows(n, modes::Chan::Y).end);
        let first_row = r.mode.rows(from, modes::Chan::Cr).start.min(r.mode.rows(from, modes::Chan::Y).start);
        r.pic.rows = rows_end;
        r.planes.to_rgb(first_row..rows_end.min(r.pic.height), &mut r.pic.px);
    }

    fn draw_line(&mut self, n: usize) {
        let r = self.rx.as_ref().unwrap();
        let flip = r.mode.family == Family::Robot36 && r.flip_votes > 0;
        let a = r.a + jump_at(&r.jumps, n);
        let writes = read_line(&self.steps, self.base, self.demod.lag, r.mode, a, r.b, n, flip);
        let r = self.rx.as_mut().unwrap();
        write_line(&mut r.planes, r.mode, n, writes);
    }
}


/// A finished picture's audio (as phase steps) and timing, to draw it again with the
/// slant and position adjusted by hand.
#[derive(Clone)]
pub struct Raw {
    steps: Vec<C>,
    base: u64,
    scale: f32,
    lag: usize,
    a: f64,
    b: f64,
    jumps: Vec<(usize, f64)>,
    lines: usize,
    offset: f32,
    flip: bool,
    /// The picture as decoded.
    pub pic: Picture,
}

impl Raw {
    /// Draw again with the line period changed by `ppm` (about the middle line, so the
    /// picture turns rather than slides), moved `shift_px` pixels to the right and noise
    /// smoothed `nr` times as much as the noise measured calls for (0: none, 1: as
    /// received).
    pub fn render(&self, ppm: f64, shift_px: f64, nr: f32) -> Picture {
        let mode = self.pic.mode;
        let b = self.b * (1.0 + ppm * 1e-6);
        let mid = self.lines as f64 / 2.0;
        let px_steps = mode.scan_s / mode.width as f64 * b / mode.line_s();
        let a = self.a + (self.b - b) * mid - shift_px * px_steps;
        let mut planes = Planes::with_steps(mode, self.scale, self.offset);
        for n in 0..self.lines {
            let w = read_line(&self.steps, self.base, self.lag, mode, a + jump_at(&self.jumps, n), b, n, self.flip);
            write_line(&mut planes, mode, n, w);
        }
        let mut p = self.pic.clone();
        let rows = p.rows.min(p.height);
        let (luma_r, color_r) = crate::picture::smoothing(p.noise, nr);
        planes.denoise(0..rows, luma_r, color_r);
        planes.to_rgb(0..rows, &mut p.px);
        p.clock_ppm = ((1.0 + p.clock_ppm as f64 * 1e-6) * (1.0 + ppm * 1e-6) * 1e6 - 1e6) as f32;
        p
    }
}

fn write_line(planes: &mut Planes, mode: &Mode, n: usize, writes: Vec<(modes::Chan, Vec<C>)>) {
    for (chan, sums) in writes {
        let vals: Vec<f32> = sums.iter().map(|&c| planes.value(c).unwrap_or(0.0)).collect();
        for row in mode.rows(n, chan) {
            if row < mode.height {
                planes.row_mut(chan, row).copy_from_slice(&vals);
                if let Some(s) = planes.steps_row_mut(chan, row) {
                    s.copy_from_slice(&sums);
                }
            }
        }
    }
}

/// Each pixel's summed phase steps for line `n`, with line n starting at `a + b n` (steps).
fn read_line(steps: &[C], base: u64, lag: usize, mode: &Mode, a: f64, b: f64, n: usize, flip: bool) -> Vec<(modes::Chan, Vec<C>)> {
    let k = b / mode.line_s();
    // Sync times are found on the filtered samples, but each phase step spans the `lag`
    // samples before it, so the steps for time t sit about lag/2 later; measured on test
    // signals at 8 and 48 kHz (tests/align.rs).
    let start = a + b * n as f64 + (lag as f64 - 2.0) / 2.0;
    let sum = |x0: f64, x1: f64| -> C {
        let lo = (x0.round() as i64 - base as i64).max(0) as usize;
        let hi = ((x1.round() as i64 - base as i64).max(0) as usize).min(steps.len());
        steps.get(lo..hi).unwrap_or(&[]).iter().fold(C::default(), |s, c| s.add(*c))
    };
    let mut t = 0.0;
    let mut writes = Vec::new();
    for s in mode.segs(n ^ flip as usize) {
        if let Seg::Scan { chan, s: dur } = s {
            let w = mode.width;
            let px = dur / w as f64;
            // A window of steps reaches half a lag beyond each end; keep the first and
            // last pixels from reading the tones either side of the scan.
            let edge = lag as f64 / 2.0;
            let (lo, hi) = (start + t * k + edge, start + (t + dur) * k - edge);
            let vals: Vec<C> = (0..w)
                .map(|x| {
                    let a = (start + (t + x as f64 * px) * k).clamp(lo, hi - 1.0);
                    let mut b = (start + (t + (x + 1) as f64 * px) * k).clamp(lo, hi);
                    if b.round() <= a.round() {
                        b = a + 1.0;
                    }
                    sum(a, b)
                })
                .collect();
            writes.push((chan, vals));
        }
        t += s.secs();
    }
    writes
}

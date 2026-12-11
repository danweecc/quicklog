//! WeFax (HF radiofax) receive, and a test-signal encoder.
//!
//! A chart is sent as frequency modulation of a 1900 Hz audio tone: 1500 Hz is black and
//! 2300 Hz white, one grey scan per line at 60, 90, 120 (the usual) or 240 lines a
//! minute. A transmission is:
//!
//! 1. The start tone, about 5 s: black and white alternating at 300 Hz (index of
//!    cooperation 576, 1810 pixels a line) or 675 Hz (IOC 288, 905 pixels).
//! 2. Phasing, about 30 s: lines of black with a white pulse 5% of a line long where the
//!    line starts.
//! 3. The chart.
//! 4. The stop tone: 450 Hz alternation for 5 s, then black.
//!
//! The decoder hears the start and stop tones as a steady alternation of the demodulated
//! level, finds the line rate and the line start by folding the phasing lines, and
//! measures the line period from where the phasing pulse falls line after line, so a
//! sound card whose clock is off still gives a straight chart. Without a start tone or
//! phasing (tuned in late, or started by hand) the chart is drawn from where it starts,
//! and the slant and shift can be set by hand afterwards ([`FaxRaw::render`]).

use crate::demod::{Demod, C, CENTER_HZ};
use crate::modes::{self, Mode};
use crate::picture::Picture;
use crate::{BLACK_HZ, WHITE_HZ};
use std::f64::consts::PI;

/// Alternation rates, Hz: start for IOC 576, stop, start for IOC 288.
pub const START_576_HZ: f32 = 300.0;
pub const STOP_HZ: f32 = 450.0;
pub const START_288_HZ: f32 = 675.0;
const TONES: [f32; 3] = [START_576_HZ, STOP_HZ, START_288_HZ];
/// Tone detection block, s.
const BLOCK_S: f64 = 0.1;
/// Energy of the level at the alternation rate against its mean at nearby rates (noise
/// alone: about 1, rarely above 5 in a block, and never for 15 blocks running).
const TONE_RATIO: f64 = 6.0;
/// Nearby rates compared with, Hz from the tone.
const AROUND: [f64; 6] = [-100.0, -70.0, -40.0, 40.0, 70.0, 100.0];
/// Blocks in a row for a start or stop tone (1.5 s).
const TONE_BLOCKS: u32 = 15;
/// Signal folded to find the line rate and phase, s (after the start tone).
const FOLD_S: f64 = 6.0;
/// Phasing pulse, share of a line.
const PULSE: f64 = 0.05;
/// Folded phasing contrast needed (white pulse against the black rest, 0..1).
const MIN_PHASING: f32 = 0.3;
/// Longest phasing followed, s (it is usually 30).
const MAX_PHASING_S: f64 = 40.0;
/// Longest chart, lines.
pub const MAX_ROWS: usize = 4000;
/// Signal kept while idle, s.
const IDLE_KEEP_S: f64 = 12.0;

pub enum FaxEvent {
    /// A start tone was heard (the line rate is found from the phasing that follows).
    StartTone { ioc: u32 },
    /// The chart begins: the mode, and whether phasing placed the lines.
    Started { mode: &'static Mode, phased: bool },
    /// More rows.
    Progress,
    Finished(Picture, FaxRaw),
}

enum State {
    Idle,
    /// Start tone being heard; it ends at the first of two quiet blocks.
    Tone { ioc: u32, quiet: u32, quiet_at: u64 },
    /// Waiting for enough signal after `from` to find the phasing.
    Phasing { ioc: u32, from: u64 },
    /// Following the phasing pulse line by line.
    Track { ioc: u32, lpm: u32, polarity: f32, a: f64, period: f64, k: usize, hits: Vec<(usize, f64)>, misses: usize, score: f32 },
    Image,
}

struct Rx {
    /// Line 0 starts here (absolute step) and lines are `period` steps apart.
    a: f64,
    period: f64,
    nominal: f64,
    pic: Picture,
    /// Where each row drawn so far starts (absolute step).
    starts: Vec<f64>,
    /// The line-start mark being followed, once one is known.
    mark: Option<Mark>,
    /// Without a mark: the next row from which to look for one.
    probe_from: usize,
    /// Rows the timing slipped in the middle of: (row, pixel from which the rest of the
    /// row is drawn from `start`, start).
    splits: Vec<(usize, usize, f64)>,
    /// Each row's line length against `period`, steps (empty: all `period`): the final
    /// pass stretches a row so it runs from its own mark to the next row's.
    dp: Vec<f64>,
    /// Each row's mark edges against where the row puts them (see [`Bend`]).
    bends: Vec<Bend>,
    /// The line start is known from phasing: a mark must be there.
    phased: bool,
}

/// A stretch a few percent of a line long, the same in every line (a chart's black margin
/// bar, or the phasing pulse), followed line by line. It keeps the chart straight and in
/// place: through the sender's clock drift, and through audio the sound path lost (the
/// chart then jumps sideways at once, and the mark with it).
struct Mark {
    /// +1 a white mark on darker lines, -1 a black one on lighter lines.
    pol: f32,
    /// Length, steps.
    w: f64,
    /// The mark starts `phi` steps after `a + y period` on the current row, and moves
    /// `drift` steps a row.
    phi: f64,
    drift: f64,
    /// Contrast when it was found.
    score: f32,
    /// Rows whose mark was somewhere else: (row, phase): enough of them in a row that
    /// agree is a jump.
    pending: Vec<(usize, f64)>,
    /// Found only over the whole chart (noise or dark chart elements hide it on single
    /// rows): where it starts after each row's start, steps. Each row's mark is then looked
    /// for close to there, and rows where it is not seen go by the timing of the rest.
    near: Option<f64>,
}

/// Share of a mark's steps that must be on its side for its edges to be trusted, at
/// most; on a noisy chart, `SOLID_SLACK` under what the chart's middle row has.
const SOLID: f64 = 0.9;
const SOLID_SLACK: f64 = 0.1;
/// A mark this far from where it is expected (share of a line) counts as somewhere else.
const MARK_TOL: f64 = 0.012;
/// Rows that must agree on a new place before the chart is moved there.
const JUMP_ROWS: usize = 5;
/// How far (share of a line) from where the whole chart shows it a hidden mark is looked
/// for on each row.
const NEAR: f64 = 0.04;
/// Readings either side of a row whose median places it in the final pass.
const SMOOTH_ROWS: usize = 12;
/// Rows folded when looking for a mark.
const PROBE_ROWS: usize = 16;

pub struct FaxDecoder {
    /// Steps per second.
    rate: f32,
    scale: f32,
    /// Running sum of the last `win` steps (smoothing over about a pixel).
    hist: Vec<C>,
    hpos: usize,
    hsum: C,
    /// Level (0 black ..= 65535 white) per step, `base` being the absolute index of [0].
    lv: Vec<u16>,
    base: u64,
    /// Tone detection: current block's start (absolute) and runs of blocks per tone.
    block: usize,
    runs: [u32; 3],
    /// Forced line rate (None: from the phasing, 120 without).
    lpm: Option<u32>,
    /// Listen for start tones.
    pub listen: bool,
    state: State,
    rx: Option<Rx>,
    demod: Option<Demod>,
}

impl FaxDecoder {
    /// Decode the phase steps of a [`Demod`] (`rate` steps a second, `scale` its
    /// [`Demod::scale`]), e.g. those an SSTV [`crate::Decoder`] made already.
    pub fn new(rate: f32, scale: f32) -> FaxDecoder {
        let win = ((rate / 3620.0).round() as usize).max(1);
        FaxDecoder {
            rate,
            scale,
            hist: vec![C::default(); win],
            hpos: 0,
            hsum: C::default(),
            lv: Vec::new(),
            base: 0,
            block: (rate as f64 * BLOCK_S).round() as usize,
            runs: [0; 3],
            lpm: None,
            listen: true,
            state: State::Idle,
            rx: None,
            demod: None,
        }
    }

    /// Decode audio at `audio_rate` (its own demodulator).
    pub fn for_audio(audio_rate: u32) -> FaxDecoder {
        let d = Demod::new(audio_rate);
        let mut f = FaxDecoder::new(d.rate, d.scale());
        f.demod = Some(d);
        f
    }

    pub fn feed_audio(&mut self, audio: &[f32]) -> Vec<FaxEvent> {
        let mut steps = Vec::with_capacity(audio.len());
        if let Some(d) = &mut self.demod {
            d.feed(audio, &mut steps);
        }
        self.feed(&steps)
    }

    /// Lines a minute to decode at (None: found from the phasing, else 120).
    pub fn set_lpm(&mut self, lpm: Option<u32>) {
        self.lpm = lpm;
    }

    fn end(&self) -> u64 {
        self.base + self.lv.len() as u64
    }

    /// A chart is coming in (or its start tone or phasing).
    pub fn busy(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    pub fn receiving(&self) -> bool {
        self.rx.is_some()
    }

    /// What is happening, for the status line.
    pub fn status(&self) -> Option<String> {
        match &self.state {
            State::Idle => None,
            State::Tone { ioc, .. } => Some(format!("WeFax start tone (IOC {ioc})")),
            State::Phasing { .. } => Some("WeFax: finding the phasing".into()),
            State::Track { lpm, k, .. } => Some(format!("WeFax {lpm} LPM: phasing, line {k}")),
            State::Image => None,
        }
    }

    pub fn picture(&self) -> Option<&Picture> {
        self.rx.as_ref().map(|r| &r.pic).filter(|p| p.rows > 0)
    }

    /// Start a chart here without a start tone (IOC 576 unless the mode says otherwise):
    /// phasing is still looked for, else the lines start now.
    pub fn start_now(&mut self, ioc: u32) {
        self.state = State::Phasing { ioc, from: self.end() };
        self.rx = None;
    }

    /// End the chart coming in.
    pub fn finish(&mut self) -> Option<(Picture, FaxRaw)> {
        self.state = State::Idle;
        // The last rows, too late to have their mark checked against the next.
        if let Some(rx) = &mut self.rx {
            let w = rx.pic.width;
            while rx.starts.len() < MAX_ROWS {
                let y = rx.starts.len();
                let start = rx.a + rx.period * y as f64 + rx.mark.as_ref().map(|m| m.phi + m.drift * (y + 1 - rx.pic.rows.max(1)) as f64).unwrap_or(0.0);
                if start + rx.period > self.base as f64 + self.lv.len() as f64 {
                    break;
                }
                rx.starts.push(start);
                rx.pic.px.extend(row(&self.lv, self.base as f64, start, rx.period, w));
                rx.pic.rows += 1;
                rx.pic.height = rx.pic.rows;
            }
        }
        let rx = self.rx.take()?;
        let rows = rx.pic.rows;
        if rows == 0 {
            return None;
        }
        Some(self.close(rx, rows))
    }

    fn close(&mut self, mut rx: Rx, rows: usize) -> (Picture, FaxRaw) {
        rx.starts.truncate(rows.min(rx.pic.rows));
        let mut tidied = self.tidy(&mut rx);
        if !tidied {
            // No mark the rows showed one by one: looked for over the whole chart.
            let other = self.rx.replace(rx);
            let found = self.probe(0);
            rx = std::mem::replace(&mut self.rx, other).expect("put back above");
            if let Some((m, _)) = found {
                let kept = rx.mark.replace(m);
                tidied = self.tidy(&mut rx);
                if !tidied {
                    rx.mark = kept;
                }
            }
        }
        if tidied {
            self.mend_rows(&mut rx);
            let w = rx.pic.width;
            rx.pic.px.clear();
            for (y, &st) in rx.starts.iter().enumerate() {
                let split = rx.splits.iter().find(|s| s.0 == y).map(|s| (s.1, s.2));
                let per = rx.period + rx.dp.get(y).copied().unwrap_or(0.0);
                let bend = rx.bends.get(y).copied().unwrap_or_default();
                rx.pic.px.extend(row_split(&self.lv, self.base as f64, st, split, per, w, bend));
            }
        }
        let mut pic = rx.pic;
        if let Some(b) = rx.bends.first().filter(|b| b.bar > 0.0) {
            trim_bar(&mut pic, b.bar);
        }
        pic.rows = rows.min(pic.rows);
        pic.height = pic.rows;
        pic.px.truncate(pic.width * pic.height);
        let starts = &rx.starts[..pic.rows.min(rx.starts.len())];
        let first = starts.iter().copied().fold(rx.a, f64::min);
        let last = starts.iter().copied().fold(rx.a, f64::max);
        let from = (first.floor() as i64 - self.base as i64).max(0) as usize;
        let to = ((last + rx.period * 2.0).ceil() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        let off = (self.base + from as u64) as f64;
        let splits = rx.splits.iter().filter(|s| s.0 < starts.len()).map(|s| (s.0, s.1, s.2 - off)).collect();
        let mut dp = rx.dp.clone();
        dp.resize(starts.len(), 0.0);
        let mut bends = rx.bends.clone();
        bends.resize(starts.len(), Bend::default());
        let raw = FaxRaw { lv: self.lv[from..to.max(from)].to_vec(), starts: starts.iter().map(|s| s - off).collect(), splits, dp, bends, period: rx.period, nominal: rx.nominal, rate: self.rate, pic: pic.clone() };
        (pic, raw)
    }

    /// The finished chart, once more: the mark's edges measured on every row, a straight
    /// line fitted through them between jumps (the drift of two clocks is steady; a jump is
    /// lost audio, or a radio's audio clock slipping a few milliseconds now and then), and
    /// every row placed on its line, so the mark's edge comes out straight. False if there
    /// is no mark to go by.
    fn tidy(&self, rx: &mut Rx) -> bool {
        // Where a jump was not believed, the rows were looked at about where they had been
        // put by it: once placed by the rest, they are looked at again there.
        match self.tidy_once(rx) {
            None => false,
            Some(false) => true,
            Some(true) => {
                self.tidy_once(rx);
                true
            }
        }
    }

    /// [`tidy`](Self::tidy) once: None if there is no mark to go by, else whether a jump
    /// in the readings was not believed.
    fn tidy_once(&self, rx: &mut Rx) -> Option<bool> {
        let Some(m) = &rx.mark else { return None };
        let (p, pol, score) = (rx.period, m.pol, m.score);
        // Where the mark's middle is on each row (searched over the whole line), against
        // the nominal line start, kept on the same side of the circle as the row before.
        // Twice: the second time with the mark as wide as the first found it.
        // Each row's mark is looked for close to where most rows have it against where the
        // row was placed (the rows already follow the mark, jumps and all), so dark chart
        // elements elsewhere on the line (a label's black block) are not taken for it.
        let near = m.near.or_else(|| {
            let mut v: Vec<f64> = rx.starts.iter().step_by(4).filter_map(|&st| self.find_mark(st, p, m.w, pol).filter(|f| f.1 >= (0.4 * score).max(0.2)).map(|f| wrap(f.0 - st, p))).collect();
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied()
        });
        let measure = |w: f64| -> (Vec<(usize, f64)>, f64) {
            // Every row's mark: (row, middle, width, how solid).
            let mut found: Vec<(usize, f64, f64, f64)> = Vec::new();
            for (y, &st) in rx.starts.iter().enumerate() {
                let seen = match near {
                    Some(o) => self.find_mark_in(st + o + 0.5 * (m.w - w), NEAR * p, p, w, pol),
                    None => self.find_mark(st, p, w, pol),
                };
                let Some((at, c)) = seen else { continue };
                if c < (0.4 * score).max(0.2) {
                    continue;
                }
                if let Some((e1, e2)) = self.edges(at, w, pol) {
                    found.push((y, 0.5 * (e1 + e2), e2 - e1, self.solid(e1, e2, pol)));
                }
            }
            // The whole mark as dark (or light) as a mark is on this chart: a row the noise
            // broke up reads its edges anywhere. On a noisy chart no row is all dark, so
            // the bar is set by the chart's own rows (most of them pass).
            let mut so: Vec<f64> = found.iter().map(|f| f.3).collect();
            so.sort_by(f64::total_cmp);
            let need = so.get(so.len() / 2).map_or(0.0, |m| (m - SOLID_SLACK).min(SOLID));
            let mut pts: Vec<(usize, f64)> = Vec::new();
            let mut widths = Vec::new();
            for &(y, mid, wd, s) in &found {
                if s < need {
                    continue;
                }
                let mut u = mid - p * y as f64;
                if let Some(&(_, prev)) = pts.last() {
                    u = prev + wrap(u - prev, p);
                }
                pts.push((y, u));
                widths.push(wd);
            }
            widths.sort_by(f64::total_cmp);
            let width = widths.get(widths.len() / 2).copied().unwrap_or(w);
            (pts, width)
        };
        let (mut pts, mut width) = measure(m.w);
        if pts.len() >= 16 && (width / m.w - 1.0).abs() > 0.1 {
            (pts, width) = measure(width);
        }
        // Too few rows show it to go by (a mark found on a few rows early that is not the
        // chart's own): the whole chart is looked at instead.
        if pts.len() < 16 || pts.len() * 4 < rx.starts.len() {
            return None;
        }
        // How far one row's reading wanders (from neighbouring rows), so a jump of a few
        // steps is told from noise.
        let mut d: Vec<f64> = pts.windows(2).filter(|q| q[1].0 == q[0].0 + 1).map(|q| (q[1].1 - q[0].1).abs()).collect();
        d.sort_by(f64::total_cmp);
        let sigma = d.get(d.len() / 2).map_or(2.0, |&m| 1.4826 * m / std::f64::consts::SQRT_2);
        let tol = (5.0 * sigma).max(6.0);
        // Runs between jumps: a reading away from its run's last few starts a new run once
        // the next readings agree with it (else it is a stray reading, dropped).
        let mut segs: Vec<Vec<(usize, f64)>> = Vec::new();
        let mut cand: Vec<(usize, f64)> = Vec::new();
        let level = |v: &[(usize, f64)]| {
            let mut t: Vec<f64> = v[v.len().saturating_sub(5)..].iter().map(|q| q.1).collect();
            t.sort_by(f64::total_cmp);
            t[t.len() / 2]
        };
        for &q in &pts {
            match segs.last_mut() {
                Some(seg) if (q.1 - level(seg)).abs() < tol => {
                    seg.push(q);
                    cand.clear();
                }
                _ => {
                    if cand.last().is_some_and(|c| (q.1 - c.1).abs() >= tol) {
                        cand.clear();
                    }
                    cand.push(q);
                    if cand.len() >= 3 || segs.is_empty() {
                        segs.push(std::mem::take(&mut cand));
                    }
                }
            }
        }
        // A short run that the chart comes back from is not a jump: chart lines passing
        // close to the mark for a few rows.
        let mut k = 1;
        while k + 1 < segs.len() {
            if segs[k].len() < 12 && (level(&segs[k - 1]) - segs[k + 1][..segs[k + 1].len().min(5)].iter().map(|q| q.1).fold(0.0, |a, b| a + b) / segs[k + 1].len().min(5) as f64).abs() < tol {
                segs.remove(k);
                let next = segs.remove(k);
                segs[k - 1].extend(next);
            } else {
                k += 1;
            }
        }
        let slope = |runs: &[Vec<(usize, f64)>]| -> f64 {
            let (mut sxy, mut sxx) = (0.0, 0.0);
            for r in runs.iter().filter(|r| r.len() >= 2) {
                let n = r.len() as f64;
                let mx = r.iter().map(|q| q.0 as f64).sum::<f64>() / n;
                let my = r.iter().map(|q| q.1).sum::<f64>() / n;
                sxy += r.iter().map(|q| (q.0 as f64 - mx) * (q.1 - my)).sum::<f64>();
                sxx += r.iter().map(|q| (q.0 as f64 - mx).powi(2)).sum::<f64>();
            }
            if sxx > 0.0 { sxy / sxx } else { 0.0 }
        };
        let mut dropped = false;
        // A jump is believed only if the chart goes on from the rows before it better when
        // drawn there, and the mark is no longer where it was: else the readings after it
        // are of something else (a label's or the grey scale's black block where the rows
        // had been placed by it), and those rows go by the timing of the rest.
        {
            let w = rx.pic.width;
            let draw = |u: f64, y: usize| row(&self.lv, self.base as f64, u + p * y as f64 - 0.5 * width, p, w);
            let drift = slope(&segs.iter().filter(|s| s.len() >= 3).cloned().collect::<Vec<_>>());
            let mut keep = vec![true; segs.len()];

            let mut last: Option<usize> = None;
            for k in 0..segs.len() {
                if let Some(j) = last {
                    // Where the last run believed would be by now (the clocks' drift on).
                    let y0 = segs[k][0].0;
                    let was = level(&segs[j]) + drift * (y0 - segs[j].last().unwrap().0) as f64;
                    let now = segs[k][..segs[k].len().min(5)].iter().map(|q| q.1).sum::<f64>() / segs[k].len().min(5) as f64;
                    if (now - was).abs() >= tol.max(0.03 * p) && y0 + 4 <= rx.starts.len() {
                        // Over a few rows at a time and a few pixels at a time, so noise
                        // counts little.
                        let prof = |rows: Vec<Vec<u8>>| -> Vec<f64> {
                            let n = rows.len() as f64;
                            (0..w / 8).map(|b| rows.iter().map(|r| r[b * 8..b * 8 + 8].iter().map(|&v| v as f64).sum::<f64>()).sum::<f64>() / (8.0 * n)).collect()
                        };
                        // The last rows of the run believed (rows between it and this one may
                        // already be after the jump).
                        let end = segs[j].last().unwrap().0;
                        let before = prof(segs[j].iter().rev().take(4).map(|q| draw(level(&segs[j]) + drift * (q.0 as f64 - end as f64), q.0)).collect());
                        let diff = |a: &[f64]| a.iter().zip(&before).map(|(x, y)| (x - y).abs()).sum::<f64>();
                        let stay = diff(&prof((y0..y0 + 4).map(|y| draw(was, y)).collect()));
                        let go = diff(&prof((y0..y0 + 4).map(|y| draw(now, y)).collect()));
                        // And the mark not still where it was (the grey scale's black block
                        // read for it while the mark goes on in its place).
                        let seen = |u: f64| -> f64 {
                            let c: Vec<f64> = (y0..y0 + 8.min(rx.starts.len() - y0)).filter_map(|y| self.find_mark_in(u + p * y as f64 - 0.5 * width, 0.005 * p, p, width, pol).map(|f| f.1 as f64)).collect();
                            c.iter().sum::<f64>() / c.len().max(1) as f64
                        };
                        if go > stay || seen(was) > 0.7 * seen(now) {
                            keep[k] = false;
                            dropped = true;
                            continue;
                        }
                    }
                }
                last = Some(k);
            }
            let mut i = 0;
            segs.retain(|_| {
                i += 1;
                keep[i - 1]
            });
        }
        // One slope for the whole chart (the two clocks' difference does not change; the
        // runs differ only in where they sit), each run its own place on it.
        let runs: Vec<&Vec<(usize, f64)>> = segs.iter().filter(|s| s.len() >= 3).collect();
        let all: Vec<Vec<(usize, f64)>> = runs.iter().map(|r| r.to_vec()).collect();
        let b0 = slope(&all);
        // Again without the readings far off the rows about them (chart lines at the mark).
        // Against the rows about them, not one line through the run: the timing may also
        // slide steadily for a while (the sound path's clock changing) and come back.
        let local: Vec<Vec<f64>> = all.iter().map(|r| running_median(&r.iter().map(|q| q.1 - b0 * q.0 as f64).collect::<Vec<_>>(), SMOOTH_ROWS)).collect();
        let mut res: Vec<f64> = all.iter().zip(&local).flat_map(|(r, l)| r.iter().zip(l).map(move |(q, m)| (q.1 - b0 * q.0 as f64 - m).abs())).collect();
        res.sort_by(f64::total_cmp);
        let lim = (3.0 * res.get(res.len() / 2).copied().unwrap_or(0.0)).max(3.0);
        let kept: Vec<Vec<(usize, f64)>> = all
            .iter()
            .zip(&local)
            .map(|(r, l)| r.iter().zip(l).filter(|(q, m)| (q.1 - b0 * q.0 as f64 - *m).abs() <= lim).map(|(q, _)| *q).collect::<Vec<_>>())
            .collect();
        let b = slope(&kept);
        // Within a run, smaller steps that last: the timing moving a few steps and staying
        // there (a short slip, or the path changing). Each is found where the readings
        // either side differ by much more than their noise could make them. Between steps
        // the rows follow their readings' running median (a slide is followed too).
        let mut fits: Vec<(usize, usize, Vec<(usize, f64)>, f64)> = Vec::new();
        for k in kept.iter().filter(|k| !k.is_empty()) {
            let res: Vec<f64> = k.iter().map(|q| q.1 - b * q.0 as f64).collect();
            let mut cuts = vec![0, res.len()];
            split_steps(&res, 0, res.len(), sigma, &mut cuts);
            cuts.sort();
            cuts.dedup();
            for c in cuts.windows(2) {
                let m = running_median(&res[c[0]..c[1]], SMOOTH_ROWS);
                let v: Vec<(usize, f64)> = k[c[0]..c[1]].iter().map(|q| q.0).zip(m).collect();
                fits.push((k[c[0]].0, k[c[1] - 1].0, v, b));
            }
        }
        if fits.is_empty() {
            return None;
        }
        // A piece's place at row `y` (between its readings, a share of each; outside them,
        // its end).
        let at = |f: &(usize, usize, Vec<(usize, f64)>, f64), y: usize| -> f64 {
            let v = &f.2;
            let i = v.partition_point(|q| q.0 <= y);
            let off = match (i.checked_sub(1).map(|j| v[j]), v.get(i)) {
                (Some(a), Some(c)) => a.1 + (c.1 - a.1) * (y - a.0) as f64 / (c.0 - a.0) as f64,
                (Some(a), None) => a.1,
                (None, Some(c)) => c.1,
                (None, None) => 0.0,
            };
            off + f.3 * y as f64 + p * y as f64
        };
        for (y, st) in rx.starts.iter_mut().enumerate() {
            // The run this row is in; between runs, the nearer one.
            let f = match fits.iter().position(|f| f.0 > y) {
                Some(0) => &fits[0],
                Some(i) if y > fits[i - 1].1 && fits[i].0 - y < y - fits[i - 1].1 => &fits[i],
                Some(i) => &fits[i - 1],
                None => fits.last().unwrap(),
            };
            *st = at(f, y) - 0.5 * width;
        }
        // Where the timing stepped, the row it happened in is part one, part the other:
        // drawn so, from the place (found against the rows either side) where it changed.
        rx.splits.clear();
        let place = |f: &(usize, usize, Vec<(usize, f64)>, f64), y: usize| at(f, y) - 0.5 * width;
        let w = rx.pic.width;
        for i in 1..fits.len() {
            let (f0, f1) = (&fits[i - 1], &fits[i]);
            if f1.0 > f0.1 + 3 || f0.1 == 0 || f1.0 + 1 >= rx.starts.len() {
                continue;
            }
            let mut best: Option<(f64, usize, usize, bool)> = None;
            for r in f0.1..f1.0.max(f0.1 + 1) {
                let draw = |st: f64| row(&self.lv, self.base as f64, st, p, w);
                let (a, b) = (draw(place(f0, r)), draw(place(f1, r)));
                let (up, down) = (draw(place(f0, r - 1)), draw(place(f1, r + 1)));
                let refv: Vec<f64> = (0..w).map(|x| 0.5 * (up[x] as f64 + down[x] as f64)).collect();
                let mut pa = vec![0.0; w + 1];
                let mut pb = vec![0.0; w + 1];
                for x in 0..w {
                    pa[x + 1] = pa[x] + (a[x] as f64 - refv[x]).abs();
                    pb[x + 1] = pb[x] + (b[x] as f64 - refv[x]).abs();
                }
                for c in 0..=w {
                    let cost = pa[c] + (pb[w] - pb[c]);
                    if best.is_none_or(|bb| cost < bb.0) {
                        best = Some((cost, r, c, true));
                    }
                }
            }
            if let Some((_, r, c, _)) = best {
                // The row up to `c` as the run before, the rest as the run after.
                rx.starts[r] = place(f0, r);
                if c < w {
                    if c == 0 {
                        rx.starts[r] = place(f1, r);
                    } else {
                        rx.splits.push((r, c, place(f1, r)));
                    }
                }
                for y in r + 1..f1.0 {
                    rx.starts[y] = place(f1, y);
                }
            }
        }
        self.follow_mark(rx, width);
        Some(dropped)
    }

    /// One row out of line at its start: the timing slipped for part of one row only (the
    /// sound path losing or holding back a moment of audio, made up again within the
    /// row), so the row's start and its mark are off while the rest of the row and the
    /// rows either side are in place: a short line sticking out of the bar. Such a row is drawn in two parts: up to where it comes
    /// back into line (found against the rows either side) from where its own mark is,
    /// the rest from where the row belongs.
    fn mend_rows(&self, rx: &mut Rx) {
        let Some(m) = &rx.mark else { return };
        let (pol, score) = (m.pol, m.score);
        let n = rx.starts.len();
        let w = rx.pic.width;
        let p = rx.period;
        let bar = rx.bends.first().map_or(0.0, |b| b.bar);
        if n < 3 || bar <= 0.0 {
            return;
        }
        let width = bar / w as f64 * p;
        let tol = (0.003 * p).max(8.0);
        let draw = |rx: &Rx, y: usize, st: f64| -> Vec<u8> {
            let per = p + rx.dp.get(y).copied().unwrap_or(0.0);
            row(&self.lv, self.base as f64, st, per, w)
        };
        let drawn = |rx: &Rx, y: usize| -> Vec<u8> {
            let split = rx.splits.iter().find(|s| s.0 == y).map(|s| (s.1, s.2));
            let per = p + rx.dp.get(y).copied().unwrap_or(0.0);
            row_split(&self.lv, self.base as f64, rx.starts[y], split, per, w, rx.bends.get(y).copied().unwrap_or_default())
        };
        // Where each row's mark is against where the row puts it, steps.
        let off = |rx: &Rx, y: usize| -> Option<f64> {
            let (at, c) = self.find_mark_in(rx.starts[y], 0.08 * p, p, width, pol)?;
            (c as f64 >= (0.6 * score as f64).max(0.2)).then_some(at - rx.starts[y])
        };
        for y in 1..n - 1 {
            if rx.splits.iter().any(|s| s.0 == y) {
                continue;
            }
            let Some(d) = off(rx, y) else { continue };
            if d.abs() < 3.0 * tol || [y - 1, y + 1].iter().any(|&k| off(rx, k).is_none_or(|e| e.abs() > tol)) {
                continue;
            }
            let (up, down) = (drawn(rx, y - 1), drawn(rx, y + 1));
            let (a, b) = (draw(rx, y, rx.starts[y] + d), draw(rx, y, rx.starts[y]));
            let mut pa = vec![0.0f64; w + 1];
            let mut pb = vec![0.0f64; w + 1];
            for x in 0..w {
                let r = 0.5 * (up[x] as f64 + down[x] as f64);
                pa[x + 1] = pa[x] + (a[x] as f64 - r).abs();
                pb[x + 1] = pb[x] + (b[x] as f64 - r).abs();
            }
            let (cost, c) = (0..=w).map(|c| (pa[c] + pb[w] - pb[c], c)).min_by(|u, v| u.0.total_cmp(&v.0)).unwrap();
            // The part moved clearly closer to the rows either side (a noisy row gains
            // little), and it holds the mark.
            if pa[c] < 0.5 * pb[c] && cost < pb[w] && c as f64 > 1.5 * bar {
                let st = rx.starts[y];
                rx.starts[y] = st + d;
                if c < w {
                    rx.splits.push((y, c, st));
                }
                if let Some(b) = rx.bends.get_mut(y) {
                    b.left = 0.0;
                    b.right = 0.0;
                }
                rx.bends[y - 1].next = 0.0;
            }
        }
    }

    /// The straight line through the mark's readings leaves the timing's faster wander
    /// (the sound path's clock moving a fraction of a millisecond back and forth from one
    /// line to the next) in the chart, so the mark's edges come out ragged by a pixel or
    /// two. Each row is placed on its own reading instead, and stretched to end where the
    /// next row's mark is, so everything between the marks follows the timing too.
    ///
    /// A row's reading: how far its mark's two edges (and whatever sits close to them,
    /// such as a frame line) are from where they are in the chart as a whole (their
    /// median over all rows), found by sliding the row against it. Using all of the edges'
    /// shape this way is steadier than finding each edge on its own. Readings far off
    /// the rest (chart lines across the mark) are left out and the rows between good
    /// readings take a share of each.
    ///
    /// The two edges of one row also move a few steps apart from each other (the mark's
    /// width changes from row to row), so each edge is read on its own as well and the
    /// row is bent at the mark to put it on its column ([`Bend`]).
    fn follow_mark(&self, rx: &mut Rx, width: f64) {
        let p = rx.period;
        let n = rx.starts.len();
        if n < 16 {
            return;
        }
        let k = (0.007 * p).round().max(8.0) as i64;
        let reach = (0.0045 * p).round().max(4.0) as i64;
        let we = width.round() as i64;
        // Steps looked at, from the row's start: about each edge.
        let js: Vec<i64> = (-k..k).chain(we - k..we + k).collect();
        let at = |t: f64| -> f64 {
            let t = t - self.base as f64;
            let i = t.floor();
            let get = |q: f64| if q >= 0.0 && (q as usize) < self.lv.len() { self.lv[q as usize] as f64 } else { 0.0 };
            get(i) + (get(i + 1.0) - get(i)) * (t - i)
        };
        // Each row's levels from `-reach` before the first step looked at to `reach` after the last.
        let span: Vec<i64> = (-k - reach..k + reach).chain(we - k - reach..we + k + reach).collect();
        let rows: Vec<Vec<f64>> = rx.starts.iter().map(|&st| span.iter().map(|&j| at(st + j as f64)).collect()).collect();
        let half = (2 * k + 2 * reach) as usize;
        // Index into a row's levels of step js[i] moved by `sh`.
        let idx = |i: usize, sh: i64| -> usize {
            let (part, j) = if i < (2 * k) as usize { (0, i as i64) } else { (1, i as i64 - 2 * k) };
            part * half + (j + reach + sh) as usize
        };
        let median_of = |shift: &dyn Fn(usize) -> Option<f64>| -> Vec<f64> {
            (0..js.len())
                .map(|i| {
                    let mut v: Vec<f64> = (0..n).filter_map(|y| {
                        let sh = shift(y)?;
                        let s0 = sh.floor();
                        let f = sh - s0;
                        let s0 = s0 as i64;
                        Some(rows[y][idx(i, s0)] * (1.0 - f) + rows[y][idx(i, s0 + 1)] * f)
                    }).collect();
                    if v.is_empty() {
                        return 0.0;
                    }
                    v.sort_by(f64::total_cmp);
                    v[v.len() / 2]
                })
                .collect()
        };
        // Each row's shift against `tm`, over the steps `part` of `js`.
        let read_part = |tm: &[f64], part: std::ops::Range<usize>| -> Vec<Option<(f64, f64)>> {
            (0..n)
                .map(|y| {
                    let cost: Vec<f64> = (-reach..=reach).map(|sh| part.clone().map(|i| (rows[y][idx(i, sh)] - tm[i]).powi(2)).sum::<f64>()).collect();
                    let (b, _) = cost.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1))?;
                    if b == 0 || b + 1 == cost.len() {
                        return None;
                    }
                    let (c0, c1, c2) = (cost[b - 1], cost[b], cost[b + 1]);
                    let den = c0 - 2.0 * c1 + c2;
                    let d = if den > 0.0 { 0.5 * (c0 - c2) / den } else { 0.0 };
                    Some((b as f64 - reach as f64 + d.clamp(-0.5, 0.5), c1))
                })
                .collect()
        };
        let read = |tm: &[f64]| read_part(tm, 0..js.len()).into_iter().map(|r| r.map(|r| r.0)).collect::<Vec<_>>();
        // Readings whose row matches the median shape about as well as most rows do (not
        // where a chart line crosses the edge, or a burst of noise).
        let fits = |r: Vec<Option<(f64, f64)>>| -> Vec<Option<f64>> {
            let mut c: Vec<f64> = r.iter().flatten().map(|q| q.1).collect();
            c.sort_by(f64::total_cmp);
            let Some(&m) = c.get(c.len() / 2) else { return vec![None; r.len()] };
            r.into_iter().map(|q| q.filter(|q| q.1 <= 6.0 * m).map(|q| q.0)).collect()
        };
        // Against the rows as placed, then again against the rows lined up by that.
        let first = read(&median_of(&|_| Some(0.0)));
        let tm = median_of(&|y| first[y].map(|v| v.clamp(-(reach - 1) as f64, (reach - 1) as f64)));
        let mut off = read(&tm);
        // Each edge on its own.
        // Each edge on its own, over a few pixels about it (a frame line a little way off
        // has its own wander).
        let ke = ((0.002 * p).round().max(4.0) as i64).min(k);
        let mut edge_l = fits(read_part(&tm, (k - ke) as usize..(k + ke) as usize));
        let mut edge_r = fits(read_part(&tm, (3 * k - ke) as usize..(3 * k + ke) as usize));
        let mut dev: Vec<f64> = off.iter().flatten().copied().collect();
        if dev.len() < 16 {
            return;
        }
        dev.sort_by(f64::total_cmp);
        let mid = dev[dev.len() / 2];
        for v in off.iter_mut().chain(edge_l.iter_mut()).chain(edge_r.iter_mut()).flatten() {
            *v -= mid;
        }
        let mut dev: Vec<f64> = off.iter().flatten().map(|v| v.abs()).collect();
        dev.sort_by(f64::total_cmp);
        let lim = (4.0 * 1.4826 * dev[dev.len() / 2]).max(2.0);
        let good: Vec<(usize, f64)> = off.iter().enumerate().filter_map(|(y, v)| v.filter(|v| v.abs() <= lim).map(|v| (y, v))).collect();
        if good.len() < 16 {
            return;
        }
        let mut res = vec![0.0; n];
        let mut g = 0;
        for (y, r) in res.iter_mut().enumerate() {
            while g + 1 < good.len() && good[g + 1].0 <= y {
                g += 1;
            }
            let (y0, v0) = good[g];
            *r = match good.get(g + 1) {
                Some(&(y1, v1)) if y > y0 => v0 + (v1 - v0) * (y - y0) as f64 / (y1 - y0) as f64,
                _ => v0,
            };
        }
        // A row ends where the next begins, unless the timing jumped between them.
        let split_rows: Vec<usize> = rx.splits.iter().map(|s| s.0).collect();
        let split = |y: usize| split_rows.contains(&y);
        rx.dp = vec![0.0; n];
        for y in 0..n {
            let mut d = 0.0;
            if y + 1 < n && !split(y) && (rx.starts[y + 1] - rx.starts[y] - p).abs() < 0.5 {
                d = res[y + 1] - res[y];
            }
            rx.dp[y] = d;
            // The mark's middle (half a mark in) on its reading.
            let shift = res[y] - 0.5 * width / p * d;
            rx.starts[y] += shift;
            for s in rx.splits.iter_mut().filter(|s| s.0 == y) {
                s.2 += shift;
            }
        }
        // Each edge against where the row now puts it (an edge that did not match the
        // median shape, such as a chart line at it, is left where it is).
        let edge = |y: usize, e: &[Option<f64>], side: f64| -> Option<f64> { Some(e[y]? - (res[y] + side * 0.5 * width / p * rx.dp[y])) };
        let el: Vec<Option<f64>> = (0..n).map(|y| edge(y, &edge_l, -1.0)).collect();
        let er: Vec<Option<f64>> = (0..n).map(|y| edge(y, &edge_r, 1.0)).collect();
        let bar = width / p * rx.pic.width as f64;
        rx.bends = (0..n)
            .map(|y| Bend {
                left: el[y].unwrap_or(0.0),
                right: er[y].unwrap_or(0.0),
                next: 0.0,
                bar,
            })
            .collect();
        for y in 0..n.saturating_sub(1) {
            if !split(y) && (rx.starts[y + 1] - rx.starts[y] - p - rx.dp[y]).abs() < 0.5 {
                rx.bends[y].next = rx.bends[y + 1].left;
            }
        }
    }

    /// The edges of the mark (`w` steps long, polarity `pol`) expected to start near `t`,
    /// to a fraction of a step: each edge from the share of samples across it that are on
    /// either side, which averages the noise instead of picking one crossing.
    fn edges(&self, t: f64, w: f64, pol: f32) -> Option<(f64, f64)> {
        let h = 0.5 * w;
        let inside = self.mean(t + 0.3 * w, t + 0.7 * w);
        let before = self.mean(t - 1.2 * w, t - 0.6 * w);
        let after = self.mean(t + 1.6 * w, t + 2.2 * w);
        let pol = pol as f64;
        let (inside, before, after) = (inside as f64, before as f64, after as f64);
        if pol * (inside - before) < 0.3 || pol * (inside - after) < 0.3 {
            return None;
        }
        // Share of the way from outside to inside, 0..1, for each sample in [a, b).
        let share = |a: f64, b: f64, out: f64| -> Option<f64> {
            let lo = (a.round() as i64 - self.base as i64).max(0) as usize;
            let hi = (b.round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
            if hi <= lo || hi - lo < (b - a) as usize / 2 {
                return None;
            }
            Some(self.lv[lo..hi].iter().map(|&v| ((v as f64 / 65535.0 - out) / (inside - out)).clamp(0.0, 1.0)).sum())
        };
        // Leading edge: the samples before it are outside.
        let a1 = t - h;
        let e1 = a1 + (2.0 * h - share(a1, a1 + 2.0 * h, before)?);
        // Trailing edge: the samples before it are inside.
        let a2 = t + w - h;
        let e2 = a2 + share(a2, a2 + 2.0 * h, after)?;
        // Again over a narrow stretch about each, so chart lines close by count less.
        let n = (0.12 * w).max(6.0);
        let e1 = e1 - n + (2.0 * n - share(e1 - n, e1 + n, before)?);
        let e2 = e2 - n + share(e2 - n, e2 + n, after)?;
        let width = e2 - e1;
        (width > 0.6 * w && width < 1.4 * w).then_some((e1, e2))
    }

    fn level(&self, s: C) -> u16 {
        if s.re == 0.0 && s.im == 0.0 {
            return 0;
        }
        let hz = CENTER_HZ + s.arg() * self.scale / (2.0 * std::f32::consts::PI);
        (((hz - BLACK_HZ) / (WHITE_HZ - BLACK_HZ)).clamp(0.0, 1.0) * 65535.0).round() as u16
    }

    pub fn feed(&mut self, steps: &[C]) -> Vec<FaxEvent> {
        let mut ev = Vec::new();
        for &s in steps {
            let old = self.hist[self.hpos];
            self.hist[self.hpos] = s;
            self.hpos = (self.hpos + 1) % self.hist.len();
            self.hsum = C { re: self.hsum.re + s.re - old.re, im: self.hsum.im + s.im - old.im };
            if self.hpos == 0 {
                // Start the running sum afresh now and then, so rounding cannot build up.
                self.hsum = self.hist.iter().fold(C::default(), |a, &b| a.add(b));
            }
            let l = self.level(self.hsum);
            self.lv.push(l);
            if (self.end() as usize).is_multiple_of(self.block) {
                self.tone_block(&mut ev);
            }
        }
        self.advance(&mut ev);
        // Keep only what is still needed.
        let keep_from = match (&self.state, &self.rx) {
            (_, Some(rx)) => rx.starts.first().copied().unwrap_or(rx.a).min(rx.a) as u64,
            (State::Phasing { from, .. }, _) => *from,
            (State::Track { a, .. }, _) => *a as u64,
            _ => self.end().saturating_sub((IDLE_KEEP_S * self.rate as f64) as u64),
        };
        let keep_from = keep_from.saturating_sub(self.rate as u64);
        if keep_from > self.base + self.rate as u64 * 30 {
            let n = (keep_from - self.base) as usize;
            self.lv.drain(..n);
            self.base += n as u64;
        }
        ev
    }

    /// The block just completed: is it an alternation tone?
    fn tone_block(&mut self, ev: &mut Vec<FaxEvent>) {
        let n = self.block;
        if self.lv.len() < n {
            return;
        }
        let x = &self.lv[self.lv.len() - n..];
        let mean = x.iter().map(|&v| v as f64).sum::<f64>() / n as f64;
        let energy = |hz: f64| {
            let w = 2.0 * PI * hz / self.rate as f64;
            let (dr, di) = (w.cos(), -w.sin());
            let (mut pr, mut pi) = (1.0f64, 0.0f64);
            let (mut re, mut im) = (0.0, 0.0);
            for &v in x {
                let d = v as f64 - mean;
                re += d * pr;
                im += d * pi;
                (pr, pi) = (pr * dr - pi * di, pr * di + pi * dr);
            }
            re * re + im * im
        };
        let mut hit = [false; 3];
        for (j, &hz) in TONES.iter().enumerate() {
            let hz = hz as f64;
            let floor = AROUND.iter().map(|d| energy(hz + d)).sum::<f64>() / AROUND.len() as f64;
            hit[j] = energy(hz) > TONE_RATIO * floor.max(1e-9);
        }
        for j in 0..3 {
            self.runs[j] = if hit[j] { self.runs[j] + 1 } else { 0 };
        }
        let block_start = self.end() - n as u64;
        let start_ioc = if self.runs[0] >= TONE_BLOCKS {
            Some(576)
        } else if self.runs[2] >= TONE_BLOCKS {
            Some(288)
        } else {
            None
        };
        match &mut self.state {
            State::Tone { ioc, quiet, quiet_at } => {
                let on = if *ioc == 576 { hit[0] } else { hit[2] };
                if on {
                    *quiet = 0;
                } else {
                    if *quiet == 0 {
                        *quiet_at = block_start;
                    }
                    *quiet += 1;
                    if *quiet >= 2 {
                        self.state = State::Phasing { ioc: *ioc, from: *quiet_at };
                    }
                }
            }
            _ => {
                if let Some(ioc) = start_ioc.filter(|_| self.listen) {
                    // A new start tone ends any chart coming in.
                    if let Some(rx) = self.rx.take() {
                        let rows = rx.pic.rows;
                        if rows > 0 {
                            let (p, raw) = self.close(rx, rows);
                            ev.push(FaxEvent::Finished(p, raw));
                        }
                    }
                    self.runs = [0; 3];
                    self.state = State::Tone { ioc, quiet: 0, quiet_at: 0 };
                    ev.push(FaxEvent::StartTone { ioc });
                } else if self.runs[1] >= TONE_BLOCKS && self.rx.is_some() {
                    // Stop tone: the chart ended where it began.
                    let stop = block_start + n as u64 - (self.runs[1] as u64 * n as u64);
                    let rx = self.rx.take().unwrap();
                    let rows = (((stop as f64 - rx.a) / rx.period).round().max(0.0) as usize).min(rx.pic.rows);
                    self.state = State::Idle;
                    self.runs = [0; 3];
                    if rows > 0 {
                        let (p, raw) = self.close(rx, rows);
                        ev.push(FaxEvent::Finished(p, raw));
                    }
                }
            }
        }
    }

    fn advance(&mut self, ev: &mut Vec<FaxEvent>) {
        loop {
            match &mut self.state {
                State::Idle | State::Tone { .. } => return,
                State::Phasing { ioc, from } => {
                    let (ioc, from) = (*ioc, *from);
                    // Skip the first half second (the end of the tone, filter settling).
                    let t0 = from as f64 + 0.5 * self.rate as f64;
                    let t1 = t0 + FOLD_S * self.rate as f64;
                    if (self.end() as f64) < t1 {
                        return;
                    }
                    match self.find_phasing(t0, t1) {
                        Some((lpm, polarity, a, score)) => {
                            let period = self.rate as f64 * 60.0 / lpm as f64;
                            // First whole line after `from`.
                            let k0 = ((from as f64 - a) / period).ceil();
                            let a = a + k0 * period;
                            self.state = State::Track { ioc, lpm, polarity, a, period, k: 0, hits: Vec::new(), misses: 0, score };
                        }
                        None => {
                            let lpm = self.lpm.unwrap_or(120);
                            let period = self.rate as f64 * 60.0 / lpm as f64;
                            self.begin(ioc, lpm, from as f64, period, period, false, ev);
                        }
                    }
                }
                State::Track { polarity, a, period, k, .. } => {
                    let (pol, p, kk) = (*polarity, *period, *k);
                    let line = *a + p * kk as f64;
                    if (self.end() as f64) < line + 1.2 * p {
                        return;
                    }
                    // A black pulse on white lines looks like a chart's margin bar: phasing
                    // lines are also plain apart from it. (A chart is never black with a
                    // white pulse.)
                    let got = self.pulse(line, p, pol).filter(|g| pol > 0.0 || self.plain(g.0 + PULSE * p, g.0 + p));
                    let State::Track { ioc, lpm, a, period, k, hits, misses, score, .. } = &mut self.state else { unreachable!() };
                    match got {
                        Some((at, s)) if s > 0.5 * *score => {
                            hits.push((kk, at));
                            *misses = 0;
                        }
                        _ => *misses += 1,
                    }
                    *k += 1;
                    if *misses >= 2 || *k as f64 >= MAX_PHASING_S * *lpm as f64 / 60.0 {
                        let first = *k - *misses;
                        let (ioc, lpm, a0, p0) = (*ioc, *lpm, *a, *period);
                        let (a, period) = fit(hits).unwrap_or((a0, p0));
                        // Within 0.2% of the nominal line period, else keep that.
                        let (a, period) = if (period / p0 - 1.0).abs() < 0.002 { (a, period) } else { (a0, p0) };
                        self.begin(ioc, lpm, a + period * first as f64, period, p0, true, ev);
                    }
                }
                State::Image => {
                    self.draw(ev);
                    return;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn begin(&mut self, ioc: u32, lpm: u32, a: f64, period: f64, nominal: f64, phased: bool, ev: &mut Vec<FaxEvent>) {
        let mode = modes::fax(lpm, ioc).unwrap_or(&modes::FAX_MODES[2]);
        let mut pic = Picture::new(mode);
        pic.clock_ppm = ((period / nominal - 1.0) * 1e6) as f32;
        pic.sync_ok = if phased { 1.0 } else { 0.0 };
        // The mark is looked for in the chart itself (after phasing, only where the lines
        // start).
        self.rx = Some(Rx { a, period, nominal, pic, starts: Vec::new(), mark: None, probe_from: 0, splits: Vec::new(), dp: Vec::new(), bends: Vec::new(), phased });
        self.state = State::Image;
        ev.push(FaxEvent::Started { mode, phased });
    }

    fn draw(&mut self, ev: &mut Vec<FaxEvent>) {
        let mut redraw_from: Option<usize> = None;
        let mut added = false;
        loop {
            let Some(rx) = &self.rx else { return };
            let y = rx.starts.len();
            if y >= MAX_ROWS {
                break;
            }
            let (a, p) = (rx.a, rx.period);
            let nominal_start = a + p * y as f64;
            let phi = rx.mark.as_ref().map(|m| m.phi + m.drift).unwrap_or(0.0);
            // The row and the next one must be in (the mark is searched half a line
            // either side).
            if nominal_start + phi + 2.0 * p + 2.0 >= self.end() as f64 {
                break;
            }
            // Flywheel: the mark is looked for where the rows so far put it, and only if it
            // is not there is the whole line searched (where a dark block in the chart can
            // beat the real mark, so that alone never moves the chart).
            let seen = rx.mark.as_ref().map(|m| {
                let at = nominal_start + phi;
                let near = self.find_mark_in(at, MARK_TOL * p, p, m.w, m.pol).filter(|f| f.1 > (0.4 * m.score).max(0.2));
                (m.pol, m.w, near.or_else(|| self.find_mark(at, p, m.w, m.pol)))
            });
            let rx = self.rx.as_mut().unwrap();
            if let (Some(m), Some((_, _, got))) = (rx.mark.as_mut(), seen) {
                let pred = m.phi + m.drift;
                m.phi = pred;
                match got {
                    Some((at, s)) if s > (0.4 * m.score).max(0.2) => {
                        // A line is a circle: half a line late is half a line early.
                        let r = wrap(at - nominal_start - pred, p);
                        let q = pred + r;
                        if r.abs() < MARK_TOL * p {
                            m.phi += 0.25 * r;
                            m.drift = (m.drift + 0.01 * r).clamp(-0.003 * p, 0.003 * p);
                            m.pending.clear();
                        } else if s > 0.7 * m.score {
                            m.pending.push((y, q));
                            let n = m.pending.len();
                            if n >= JUMP_ROWS {
                                let recent = &m.pending[n - JUMP_ROWS..];
                                let consecutive = recent.windows(2).all(|w| w[1].0 == w[0].0 + 1);
                                let agree = recent.windows(2).all(|w| wrap(w[1].1 - w[0].1 - m.drift, p).abs() < MARK_TOL * p);
                                if consecutive && agree {
                                    // A jump: move to the new place from its first row on.
                                    let y0 = recent[0].0;
                                    // The same side of the circle for all of them.
                                    let q0 = recent[0].1;
                                    let qs: Vec<(usize, f64)> = recent.iter().map(|&(k, qk)| (k, q0 + wrap(qk - q0, p))).collect();
                                    m.phi = q0 + wrap(q - q0, p);
                                    m.pending.clear();
                                    for (k, qk) in qs {
                                        if let Some(s) = rx.starts.get_mut(k) {
                                            *s = a + p * k as f64 + qk;
                                        }
                                    }
                                    let base_rows = y0;
                                    redraw_from = Some(redraw_from.map_or(base_rows, |r: usize| r.min(base_rows)));
                                } else if n > 4 * JUMP_ROWS {
                                    m.pending.drain(..n - JUMP_ROWS);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            let start = a + p * y as f64 + rx.mark.as_ref().map(|m| m.phi).unwrap_or(0.0);
            rx.starts.push(start);
            added = true;
            // No mark yet: look for one in the last few rows.
            if rx.mark.is_none() && rx.starts.len() >= rx.probe_from + PROBE_ROWS {
                let from = rx.probe_from;
                // Overlapping looks, half the rows new each time.
                rx.probe_from += PROBE_ROWS / 2;
                if let Some((m, place)) = self.probe(from) {
                    let rx = self.rx.as_mut().unwrap();
                    let (a, p) = (rx.a, rx.period);
                    let first = place.first().map(|q| q.0).unwrap_or(from);
                    // Rows that show the mark go where it says; before them, if this is
                    // the first look, the whole chart moves with it.
                    for &(k, q) in &place {
                        rx.starts[k] = a + p * k as f64 + q;
                    }
                    let mut redo = first;
                    if from == 0 {
                        let q0 = place[0].1;
                        for k in 0..first {
                            rx.starts[k] = a + p * k as f64 + q0;
                        }
                        redo = 0;
                    }
                    rx.mark = Some(m);
                    redraw_from = Some(redraw_from.map_or(redo, |r: usize| r.min(redo)));
                }
            }
        }
        if !added && redraw_from.is_none() {
            return;
        }
        let rx = self.rx.as_mut().unwrap();
        let w = rx.pic.width;
        let from = redraw_from.unwrap_or(rx.pic.rows).min(rx.pic.rows);
        rx.pic.px.truncate(from * w);
        for y in from..rx.starts.len() {
            rx.pic.px.extend(row(&self.lv, self.base as f64, rx.starts[y], rx.period, w));
        }
        rx.pic.rows = rx.starts.len();
        rx.pic.height = rx.pic.rows;
        ev.push(FaxEvent::Progress);
        if rx.pic.rows >= MAX_ROWS {
            if let Some((p, raw)) = self.finish() {
                ev.push(FaxEvent::Finished(p, raw));
            }
        }
    }

    /// Look for a line-start mark in rows `from..` (as drawn): a solid stretch of 2 to 8%
    /// of a line, darker (or lighter) than the rest, in the same place on most of the rows
    /// (looked at row by row, so a jump among them does not hide it). Returns the mark and
    /// the rows that show it, with where it starts on each (steps after `a + k period`).
    fn probe(&self, from: usize) -> Option<(Mark, Vec<(usize, f64)>)> {
        let rx = self.rx.as_ref()?;
        const NB: usize = 400;
        let all_rows: Vec<(usize, f64)> = rx.starts.iter().copied().enumerate().skip(from).collect();
        if all_rows.len() < PROBE_ROWS / 2 {
            return None;
        }
        let all_profs: Vec<Vec<f64>> = all_rows
            .iter()
            .map(|&(_, st)| (0..NB).map(|b| self.mean(st + rx.period * b as f64 / NB as f64, st + rx.period * (b + 1) as f64 / NB as f64) as f64).collect())
            .collect();
        // Row by row; over a whole chart where noise hides the mark on single rows, a few
        // rows at a time (the mark is where it is on the rows either side).
        for group in [1usize, 8] {
            if group > 1 && all_rows.len() < 16 * group {
                break;
            }
            let rows: Vec<(usize, f64)> = all_rows.chunks(group).map(|c| c[c.len() / 2]).collect();
            let profs: Vec<Vec<f64>> = all_profs.chunks(group).map(|c| (0..NB).map(|b| c.iter().map(|p| p[b]).sum::<f64>() / c.len() as f64).collect()).collect();
            if let Some(found) = self.probe_rows(&rows, &profs, from, group > 1) {
                return Some(found);
            }
        }
        None
    }

    /// [`probe`](Self::probe) on these rows' line profiles (`NB` bins each). `whole`: over a
    /// whole chart, the place most rows show the mark at (the longest dark column), where
    /// at least half do.
    fn probe_rows(&self, rows: &[(usize, f64)], profs: &[Vec<f64>], from: usize, whole: bool) -> Option<(Mark, Vec<(usize, f64)>)> {
        let rx = self.rx.as_ref()?;
        const NB: usize = 400;
        // After phasing, a mark is first looked for where the lines start; only once none
        // turned up there is one anywhere else believed (lost audio may have moved the
        // lines, or the station's margin bar is not where its phasing pulse was), and then
        // only if nearly every row shows it.
        let early = !whole && rx.phased && from < 4 * PROBE_ROWS / 2;
        let near = |b: usize| !early || b <= 12 || b >= NB - 12;
        let need = if whole { 0.5 } else if rx.phased && !early { 0.9 } else { 0.75 };
        let mut best: Option<(f64, f32, usize, Vec<(usize, usize, f64)>, usize)> = None;
        for pol in [-1.0f32, 1.0] {
            for width in [8usize, 12, 16, 20, 24, 32] {
                // Each row's best place for such a mark.
                let mut hits = Vec::new();
                for (r, prof) in profs.iter().enumerate() {
                    let total: f64 = prof.iter().sum();
                    let mut top: Option<(f64, usize)> = None;
                    for start in (0..NB).filter(|&b| near(b)) {
                        let m: f64 = (0..width).map(|j| prof[(start + j) % NB]).sum::<f64>() / width as f64;
                        let rest = (total - m * width as f64) / (NB - width) as f64;
                        let side = |from: usize| (from..from + 5).map(|b| prof[b % NB]).sum::<f64>() / 5.0;
                        let (sl, sr) = (side(start + NB - 7), side(start + width + 2));
                        // Against the rest of the line; or, for a black bar where the
                        // chart is as dark as it (a bar among dark chart elements), against
                        // what is either side of it: light on both.
                        let mut c = 0.0;
                        let refs: &[f64] = if pol < 0.0 { &[rest, sl.min(sr)] } else { &[rest] };
                        for &refv in refs {
                            let cc = pol as f64 * (m - refv);
                            // Solid all through, with sharp edges.
                            let d = |b: usize| pol as f64 * (prof[b % NB] - refv);
                            // (Against its sides: its edge bins may be part margin.)
                            let inner = if refv == rest { start..start + width } else { start + 1..start + width - 1 };
                            let solid = !inner.into_iter().any(|b| d(b) < 0.6 * cc);
                            let sharp = if refv == rest { pol as f64 * (sl - rest) <= 0.5 * cc && pol as f64 * (sr - rest) <= 0.5 * cc } else { true };
                            if cc >= 0.35 && solid && sharp {
                                c = f64::max(c, cc);
                            }
                        }
                        if c < 0.35 || top.is_some_and(|t| c <= t.0) {
                            continue;
                        }
                        top = Some((c, start));
                    }
                    if let Some((c, start)) = top {
                        hits.push((r, start, c));
                    }
                }
                // The place most rows agree on (within 2 bins), counted from the newest
                // rows back.
                let Some(&(_, mut anchor, _)) = hits.last() else { continue };
                let near_to = |b: usize, a: usize| {
                    let d = (b as i64 - a as i64).rem_euclid(NB as i64);
                    d <= 2 || d >= NB as i64 - 2
                };
                if whole {
                    anchor = (0..NB).max_by_key(|&a| hits.iter().filter(|h| near_to(h.1, a)).count()).unwrap_or(anchor);
                }
                let close = |b: usize| near_to(b, anchor);
                let agree: Vec<(usize, usize, f64)> = hits.iter().copied().filter(|h| close(h.1)).collect();
                if (agree.len() as f64) < need * rows.len() as f64 {
                    continue;
                }
                let c = agree.iter().map(|h| h.2).sum::<f64>() / agree.len() as f64;
                // Prefer the widest that is as clear (the whole bar, not part of it).
                if best.as_ref().is_none_or(|b| c > b.0 * 1.05 || (c > b.0 * 0.95 && width > b.2)) {
                    best = Some((c, pol, width, agree, anchor));
                }
            }
        }
        let (c, pol, width, agree, anchor) = best?;
        let p = rx.period;
        let place: Vec<(usize, f64)> = agree
            .iter()
            .map(|&(r, start, _)| {
                let (k, st) = rows[r];
                // Unwrap to the side nearest the line start.
                let off = start as f64 / NB as f64;
                let off = if off > 0.5 { off - 1.0 } else { off };
                (k, st - rx.a - p * k as f64 + off * p)
            })
            .collect();
        let phi = place.last().map(|q| q.1).unwrap_or(0.0);
        Some((Mark { pol, w: p * width as f64 / NB as f64, phi, drift: 0.0, score: c as f32, pending: Vec::new(), near: whole.then(|| wrap(p * anchor as f64 / NB as f64, p)) }, place))
    }

    /// Where the mark (`w` steps, polarity `pol`) starts in the line around `at` (searched
    /// half a line either side), and how clear it is.
    fn find_mark(&self, at: f64, period: f64, w: f64, pol: f32) -> Option<(f64, f32)> {
        self.find_mark_in(at, 0.5 * period, period, w, pol)
    }

    /// [`find_mark`](Self::find_mark) searched `reach` steps either side of `at`.
    fn find_mark_in(&self, at: f64, reach: f64, period: f64, w: f64, pol: f32) -> Option<(f64, f32)> {
        let lo = at - reach;
        let i0 = (lo.round() as i64 - self.base as i64).max(0) as usize;
        let i1 = ((at + 1.5 * period + w).round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        if i1 <= i0 + period as usize {
            return None;
        }
        let mut pre = vec![0f64; i1 - i0 + 1];
        for (j, &v) in self.lv[i0..i1].iter().enumerate() {
            pre[j + 1] = pre[j] + v as f64 / 65535.0;
        }
        let at_i = |t: f64| ((t.round() as i64 - self.base as i64 - i0 as i64).clamp(0, (i1 - i0) as i64)) as usize;
        let mut best = (f64::MIN, at);
        let n = (2.0 * reach).round() as usize;
        for k in 0..n {
            let t = lo + k as f64;
            let (p0, p1, l1) = (at_i(t), at_i(t + w), at_i(t + period));
            let mark = (pre[p1] - pre[p0]) / (p1 - p0).max(1) as f64;
            let rest = (pre[l1] - pre[p1]) / (l1 - p1).max(1) as f64;
            // A black bar also against what is either side of it (light on both), where
            // the chart is as dark as the bar.
            let span = |a: f64, b: f64| {
                let (a, b) = (at_i(a), at_i(b));
                (pre[b] - pre[a]) / (b - a).max(1) as f64
            };
            let mut c = pol as f64 * (mark - rest);
            if pol < 0.0 {
                let (sl, sr) = (span(t - 0.6 * w, t - 0.15 * w), span(t + 1.15 * w, t + 1.6 * w));
                c = c.max(sl.min(sr) - mark);
            }
            if c > best.0 {
                best = (c, t);
            }
        }
        // To a fraction of a step from its edges, where they can be measured.
        let at = match self.edges(best.1, w, pol) {
            Some((e1, e2)) => 0.5 * (e1 + e2) - 0.5 * w,
            None => best.1,
        };
        Some((at, best.0 as f32))
    }

    /// Mean level (0..1) over absolute steps [a, b).
    fn mean(&self, a: f64, b: f64) -> f32 {
        let lo = (a.round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        let hi = (b.round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        if hi <= lo {
            return 0.0;
        }
        self.lv[lo..hi].iter().map(|&v| v as f32).sum::<f32>() / ((hi - lo) as f32 * 65535.0)
    }

    /// Share of the steps between the mark's edges `e1`..`e2` that are on the mark's side
    /// of half way to the levels either side of it.
    fn solid(&self, e1: f64, e2: f64, pol: f32) -> f64 {
        let w = e2 - e1;
        let (a, b) = (e1 + 0.1 * w, e2 - 0.1 * w);
        let out = 0.5 * (self.mean(e1 - 0.6 * w, e1 - 0.15 * w) + self.mean(e2 + 0.15 * w, e2 + 0.6 * w)) as f64;
        let inside = self.mean(a, b) as f64;
        let mid = 0.5 * (out + inside) * 65535.0;
        let lo = (a.round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        let hi = (b.round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        if hi <= lo {
            return 0.0;
        }
        let pol = pol as f64;
        self.lv[lo..hi].iter().filter(|&&v| pol * (v as f64 - mid) > 0.0).count() as f64 / (hi - lo) as f64
    }

    /// The stretch [a, b) is one even level (a phasing line's rest, not chart content).
    fn plain(&self, a: f64, b: f64) -> bool {
        let lo = (a.round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        let hi = (b.round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        if hi <= lo {
            return false;
        }
        // In 100 pieces (so noise averages out), at most one off the line's mean: chart
        // content crosses many.
        let m = self.mean(a, b);
        let n = 100;
        let off = (0..n).filter(|&k| (self.mean(a + (b - a) * k as f64 / n as f64, a + (b - a) * (k + 1) as f64 / n as f64) - m).abs() > 0.25).count();
        off <= 1
    }

    /// Fold [t0, t1) at each candidate line rate and find the phasing pulse: (lpm,
    /// polarity (+1 white pulse), a line start, contrast).
    fn find_phasing(&self, t0: f64, t1: f64) -> Option<(u32, f32, f64, f32)> {
        let cands: Vec<u32> = match self.lpm {
            Some(l) => vec![l],
            None => vec![60, 90, 120, 240],
        };
        const NB: usize = 400;
        let width = (NB as f64 * PULSE).round() as usize;
        let mut res = Vec::new();
        for lpm in cands {
            let period = self.rate as f64 * 60.0 / lpm as f64;
            let mut sum = [0f64; NB];
            let mut cnt = [0u32; NB];
            let lo = (t0 as u64).max(self.base);
            for i in lo..(t1 as u64).min(self.end()) {
                let ph = ((i as f64 - t0) / period).rem_euclid(1.0);
                let b = ((ph * NB as f64) as usize).min(NB - 1);
                sum[b] += self.lv[(i - self.base) as usize] as f64 / 65535.0;
                cnt[b] += 1;
            }
            let prof: Vec<f64> = (0..NB).map(|b| if cnt[b] > 0 { sum[b] / cnt[b] as f64 } else { 0.0 }).collect();
            let total: f64 = prof.iter().sum();
            // Usually a white pulse on black lines; some stations send black on white.
            let mut best = (0.0f64, 0usize, 1.0f32);
            for start in 0..NB {
                let p: f64 = (0..width).map(|j| prof[(start + j) % NB]).sum();
                let rest = (total - p) / (NB - width) as f64;
                let c = p / width as f64 - rest;
                if rest < 0.35 && c > best.0 {
                    best = (c, start, 1.0);
                }
                if rest > 0.65 && -c > best.0 {
                    best = (-c, start, -1.0);
                }
            }
            res.push((lpm, best.2, t0 + best.1 as f64 / NB as f64 * period, best.0 as f32));
        }
        let top = res.iter().map(|r| r.3).fold(0.0f32, f32::max);
        if top < MIN_PHASING {
            return None;
        }
        // A multiple of the true period folds as well (two pulses a line): take the
        // fastest rate that does nearly as well as the best.
        res.into_iter().filter(|r| r.3 >= 0.85 * top).max_by_key(|r| r.0)
    }

    /// Where the phasing pulse starts in the line expected at `line` (searched ±10%), and
    /// how clear it is.
    fn pulse(&self, line: f64, period: f64, polarity: f32) -> Option<(f64, f32)> {
        let lo = line - 0.1 * period;
        let hi = line + 0.1 * period;
        let w = PULSE * period;
        let i0 = (lo.round() as i64 - self.base as i64).max(0) as usize;
        let i1 = ((hi + period).round() as i64 - self.base as i64).clamp(0, self.lv.len() as i64) as usize;
        if i1 <= i0 + w as usize {
            return None;
        }
        // Prefix sums over the stretch.
        let mut pre = vec![0f64; i1 - i0 + 1];
        for (j, &v) in self.lv[i0..i1].iter().enumerate() {
            pre[j + 1] = pre[j] + v as f64 / 65535.0;
        }
        let at = |t: f64| ((t.round() as i64 - self.base as i64 - i0 as i64).clamp(0, (i1 - i0) as i64)) as usize;
        let mut scores = Vec::new();
        let step = 1.0;
        let mut t = lo;
        while t <= hi {
            let (p0, p1, l1) = (at(t), at(t + w), at(t + period));
            let pulse = (pre[p1] - pre[p0]) / (p1 - p0).max(1) as f64;
            let rest = (pre[l1] - pre[p1]) / (l1 - p1).max(1) as f64;
            scores.push((t, (polarity as f64 * (pulse - rest)) as f32));
            t += step;
        }
        let top = scores.iter().map(|s| s.1).fold(f32::MIN, f32::max);
        // Middle of the timings that do nearly as well (the pulse may be a little wider
        // than the window).
        let near: Vec<f64> = scores.iter().filter(|s| s.1 >= top - 0.02 * top.abs()).map(|s| s.0).collect();
        let mid = near.iter().sum::<f64>() / near.len() as f64;
        Some((mid, top))
    }
}

/// Every chart in a recording of phase steps (see [`FaxDecoder::new`]). Charts begin at
/// start tones; with none heard and `or_from_start`, one chart is read from the start
/// (phasing still found if it is there). `lpm`: as [`FaxDecoder::set_lpm`].
pub fn decode_steps(steps: &[C], rate: f32, scale: f32, lpm: Option<u32>, or_from_start: bool) -> Vec<(Picture, FaxRaw)> {
    let run = |manual: bool| {
        let mut d = FaxDecoder::new(rate, scale);
        d.set_lpm(lpm);
        if manual {
            d.start_now(576);
        }
        let mut out = Vec::new();
        for c in steps.chunks(8192) {
            for e in d.feed(c) {
                if let FaxEvent::Finished(p, raw) = e {
                    out.push((p, raw));
                }
            }
        }
        out.extend(d.finish());
        out
    };
    let got = run(false);
    if got.is_empty() && or_from_start {
        run(true)
    } else {
        got
    }
}

/// What a stretch of signal repeats at, to tell a WeFax chart from an SSTV picture when
/// neither a start tone nor a header was heard (tuned in late, or a weak signal).
///
/// A chart's lines are nearly alike one line period apart (grid lines, coastlines, text
/// and the margin bar all stand at the same place line after line), so the demodulated
/// frequency, taken per millisecond, correlates strongly with itself at the line period
/// and much less a few percent either side. The same is measured at each SSTV mode's line
/// period; whichever stands out more is what is being sent. An SSTV picture's sync pulses
/// and content can pass for a weak SSTV match in a chart (Robot 36, with its short line,
/// most often), which is why this is checked before a header-less SSTV receive.
#[derive(Debug, Clone, Copy)]
pub struct LineRate {
    /// The WeFax line rate that stands out most, lines a minute.
    pub lpm: u32,
    /// How much the signal repeats at that line period over 10 ms either side
    /// (under 0.03 for noise, 0.1 to 0.8 for a chart).
    pub fax: f32,
    /// The same at the SSTV mode's line period that stands out most.
    pub sstv: f32,
    pub sstv_mode: &'static Mode,
}

/// [`LineRate::fax`] needed to call a signal WeFax (noise alone stays under 0.03 over
/// 25 s; charts received off the air give 0.3 to 0.8, and about 0.08 with noise added to 0 dB SNR).
const FAX_REPEAT: f32 = 0.05;

impl LineRate {
    /// The signal is a WeFax chart rather than an SSTV picture.
    pub fn is_fax(&self) -> bool {
        self.fax >= FAX_REPEAT && self.fax > 1.5 * self.sstv
    }

    /// So clearly a chart that an SSTV picture coming in is dropped for it.
    pub fn is_clearly_fax(&self) -> bool {
        self.fax >= 0.08 && self.fax > 3.0 * self.sstv
    }
}

/// [`LineRate`] of phase steps (`rate` steps a second, `scale` as for
/// [`FaxDecoder::new`]); at least 8 s of them.
pub fn line_rate(steps: &[C], rate: f32, scale: f32) -> Option<LineRate> {
    let (hz, bin_s) = bins_hz(steps, rate, scale);
    if (hz.len() as f64) * bin_s < 8.0 {
        return None;
    }
    let mean = hz.iter().sum::<f32>() / hz.len() as f32;
    let x: Vec<f32> = hz.iter().map(|v| v - mean).collect();
    let n = x.len();
    let corr = |lag: usize| -> f32 {
        if lag == 0 || lag * 2 >= n {
            return 0.0;
        }
        let (a, b) = (&x[..n - lag], &x[lag..]);
        let (mut ab, mut aa, mut bb) = (0.0f64, 0.0f64, 0.0f64);
        for (p, q) in a.iter().zip(b) {
            ab += (*p * *q) as f64;
            aa += (*p * *p) as f64;
            bb += (*q * *q) as f64;
        }
        if aa <= 0.0 || bb <= 0.0 {
            0.0
        } else {
            (ab / (aa * bb).sqrt()) as f32
        }
    };
    // Peak within the clock error searched for (0.6%) against the higher of 10 ms either
    // side (the same shift at every period, so one, two and four chart lines compare
    // fairly); and the lag of the peak, bins.
    let repeat = |period_s: f64| -> (f32, usize) {
        let p = period_s / bin_s;
        let span = (p * 0.006).ceil() as i64 + 1;
        let (lag, peak) = (-span..=span)
            .map(|d| {
                let lag = (p.round() as i64 + d).max(1) as usize;
                (lag, corr(lag))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        let d = (0.010 / bin_s).round().max(span as f64 + 2.0);
        let side = corr((p - d).round() as usize).max(corr((p + d).round() as usize));
        (peak - side, lag)
    };
    let mut fax: Vec<(u32, f32, usize)> = [60u32, 90, 120, 240]
        .iter()
        .map(|&l| {
            let (r, lag) = repeat(60.0 / l as f64);
            (l, r, lag)
        })
        .collect();
    let best = fax.iter().map(|f| f.1).fold(f32::MIN, f32::max);
    // A chart repeats at two and four lines too: the fastest rate near the best is it.
    fax.retain(|f| f.1 >= 0.7 * best);
    let (lpm, mut fax, _) = *fax.iter().max_by_key(|f| f.0)?;
    // SSTV modes whose line period is one, two or four chart lines (PD 240's is exactly a
    // second) cannot be told from a chart by the period: they are left out here, and
    // their 1200 Hz sync pulse, which a chart never goes down to, tells them apart.
    let line = 60.0 / lpm as f64;
    let same = |m: &Mode| [1.0, 2.0, 4.0].iter().any(|k| (m.line_s() / (line * k) - 1.0).abs() < 0.01);
    // An SSTV mode counts only with something like its sync pulse there (a chart's grid
    // lines repeat at many periods, some of them an SSTV mode's line; a chart that never
    // goes below its black is no SSTV picture).
    let mut cands: Vec<(&'static Mode, f32)> = modes::MODES.iter().filter(|m| !same(m)).map(|m| (m, repeat(m.line_s()).0)).collect();
    cands.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (sstv_mode, sstv) = cands
        .iter()
        .find(|c| c.1 <= fax / 1.5 || low_point(&hz, bin_s, c.0.line_s()) < SYNC_SEEN_HZ)
        .copied()
        .unwrap_or((cands.first()?.0, 0.0));
    let low = low_point(&hz, bin_s, line);
    if low < SYNC_BELOW_HZ {
        fax = 0.0;
    }
    Some(LineRate { lpm, fax, sstv, sstv_mode })
}

/// The demodulated frequency per millisecond (as near as the step rate allows), Hz, and
/// the bin length, s.
fn bins_hz(steps: &[C], rate: f32, scale: f32) -> (Vec<f32>, f64) {
    let per = (rate as f64 * 0.001).round().max(1.0) as usize;
    let hz = steps
        .chunks_exact(per)
        .map(|c| {
            let s = c.iter().fold(C::default(), |a, &b| a.add(b));
            if s.re == 0.0 && s.im == 0.0 {
                CENTER_HZ
            } else {
                CENTER_HZ + s.arg() * scale / (2.0 * std::f32::consts::PI)
            }
        })
        .collect();
    (hz, per as f64 / rate as f64)
}

/// The lowest point of the signal folded at `period_s`, Hz: a chart's black, or an SSTV
/// sync pulse. Folded at each period within the clock error, a quarter of a millisecond
/// apart (a Martin sync is under 5 ms, so the lines must line up well within that); over
/// the last 16 lines, so a clock that is off does not smear it; the median of the lines
/// at each place, so noise does not pull it to the middle; smoothed over 3 ms.
fn low_point(hz: &[f32], bin_s: f64, period_s: f64) -> f32 {
    const LINES: usize = 16;
    let n = hz.len();
    let p = period_s / bin_s;
    let span = p * 0.006 + 1.0;
    let len = p.floor() as usize;
    if (n as f64) < p * (LINES as f64 + 1.0) {
        return f32::MAX;
    }
    let steps = (2.0 * span / 0.25).ceil() as usize;
    let mut col = [0.0f32; LINES];
    (0..=steps)
        .map(|k| {
            let lag = p - span + k as f64 * 0.25;
            let fold: Vec<f32> = (0..len)
                .map(|i| {
                    for (j, c) in col.iter_mut().enumerate() {
                        let at = n as f64 - (j + 1) as f64 * lag + i as f64;
                        *c = hz[(at.round() as usize).min(n - 1)];
                    }
                    col.sort_by(f32::total_cmp);
                    col[LINES / 2]
                })
                .collect();
            (0..len).map(|i| (0..3).map(|d| fold[(i + d) % len]).sum::<f32>() / 3.0).fold(f32::MAX, f32::min)
        })
        .fold(f32::MAX, f32::min)
}

/// Below this an SSTV mode's sync pulse may be there (lenient: real HF pictures smear
/// it up to about 1420 Hz), Hz.
const SYNC_SEEN_HZ: f32 = 1460.0;

/// A folded line going below this has an SSTV sync pulse (1200 Hz), not a chart's black
/// (1500 Hz), Hz.
const SYNC_BELOW_HZ: f32 = 1330.0;

/// [`decode_steps`] for audio at `audio_rate`.
pub fn decode_audio(audio: &[f32], audio_rate: u32, lpm: Option<u32>, or_from_start: bool) -> Vec<(Picture, FaxRaw)> {
    let mut d = Demod::new(audio_rate);
    let mut steps = Vec::with_capacity(audio.len());
    d.feed(audio, &mut steps);
    decode_steps(&steps, d.rate, d.scale(), lpm, or_from_start)
}

/// Where the readings `v[lo..hi]` step from one level to another and stay (binary
/// segmentation: the most telling place first, then each side again), into `cuts`.
fn split_steps(v: &[f64], lo: usize, hi: usize, sigma: f64, cuts: &mut Vec<usize>) {
    const MIN: usize = 6;
    if hi - lo < 2 * MIN {
        return;
    }
    let mut pre = vec![0.0; hi - lo + 1];
    for i in lo..hi {
        pre[i - lo + 1] = pre[i - lo] + v[i];
    }
    let total = pre[hi - lo];
    let mut best = (0.0, 0);
    for k in MIN..=(hi - lo - MIN) {
        let (n1, n2) = (k as f64, (hi - lo - k) as f64);
        let d = pre[k] / n1 - (total - pre[k]) / n2;
        let z = d.abs() * (n1 * n2 / (n1 + n2)).sqrt();
        if z > best.0 {
            best = (z, k);
        }
    }
    // A step of a few steps over a dozen rows each side; a long run of noise does not
    // reach this.
    if best.0 > 6.0 * sigma.max(1.0) {
        let k = lo + best.1;
        cuts.push(k);
        split_steps(v, lo, k, sigma, cuts);
        split_steps(v, k, hi, sigma, cuts);
    }
}

/// `x` brought into [-period/2, period/2).
/// Each value's median with up to `half` values either side.
fn running_median(v: &[f64], half: usize) -> Vec<f64> {
    (0..v.len())
        .map(|i| {
            let mut w = v[i.saturating_sub(half)..(i + half + 1).min(v.len())].to_vec();
            w.sort_by(f64::total_cmp);
            w[w.len() / 2]
        })
        .collect()
}

fn wrap(x: f64, period: f64) -> f64 {
    (x + period / 2.0).rem_euclid(period) - period / 2.0
}

/// Straight line through (line, start) pairs, dropping outliers: (start of line 0,
/// period).
fn fit(pts: &[(usize, f64)]) -> Option<(f64, f64)> {
    let lsq = |p: &[(usize, f64)]| -> Option<(f64, f64)> {
        if p.len() < 8 {
            return None;
        }
        let n = p.len() as f64;
        let mx = p.iter().map(|q| q.0 as f64).sum::<f64>() / n;
        let my = p.iter().map(|q| q.1).sum::<f64>() / n;
        let sxx: f64 = p.iter().map(|q| (q.0 as f64 - mx).powi(2)).sum();
        let sxy: f64 = p.iter().map(|q| (q.0 as f64 - mx) * (q.1 - my)).sum();
        if sxx <= 0.0 {
            return None;
        }
        let b = sxy / sxx;
        Some((my - b * mx, b))
    };
    let (a, b) = lsq(pts)?;
    let mut res: Vec<f64> = pts.iter().map(|q| (q.1 - a - b * q.0 as f64).abs()).collect();
    res.sort_by(f64::total_cmp);
    let lim = (3.0 * res[res.len() / 2]).max(1.0);
    let kept: Vec<(usize, f64)> = pts.iter().copied().filter(|q| (q.1 - a - b * q.0 as f64).abs() <= lim).collect();
    lsq(&kept).or(Some((a, b)))
}

/// A row as [`row`], or in two parts: up to pixel `split.0` from `start`, the rest from
/// `split.1`.
fn row_split(lv: &[u16], base: f64, start: f64, split: Option<(usize, f64)>, period: f64, w: usize, bend: Bend) -> Vec<u8> {
    let mut a = row_bent(lv, base, start, period, w, bend);
    if let Some((c, st)) = split {
        let b = row_bent(lv, base, st, period, w, bend);
        a[c..].copy_from_slice(&b[c..]);
    }
    a
}

/// Grey (a byte a pixel) of the line starting at `start` (absolute steps; `base` is the absolute
/// index of lv[0]).
fn row(lv: &[u16], base: f64, start: f64, period: f64, w: usize) -> Vec<u8> {
    row_bent(lv, base, start, period, w, Bend::default())
}

/// Where a row's mark edges are against where the row's place puts them, steps (later
/// positive): the row is read that much later at the mark's left edge (pixel 0) and at
/// its right edge (pixel `bar`), and the shift fades out over [`BEND_PX`] pixels after
/// the right edge and in again over the last [`BEND_PX`] before the next row's left edge
/// (`next`). Each edge of the mark then lands on its own column, while the chart, whose
/// timing is better told by the two edges together, is drawn as before.
///
/// Why each edge needs its own: the received edges move a few steps independently from
/// row to row (HF paths smear a fast change of tone differently each time), so no one
/// place for a row puts both on their column.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bend {
    pub left: f64,
    pub right: f64,
    pub next: f64,
    /// The mark's right edge, pixels from the row's start (0: no bend).
    pub bar: f64,
}

/// Pixels over which a [`Bend`] fades.
const BEND_PX: f64 = 8.0;

impl Bend {
    /// Steps to read pixel position `x` (0..w) later by.
    fn at(&self, x: f64, w: f64) -> f64 {
        if self.bar <= 0.0 {
            return 0.0;
        }
        if x <= self.bar {
            self.left + (self.right - self.left) * (x / self.bar).max(0.0)
        } else if x < self.bar + BEND_PX {
            self.right * (1.0 - (x - self.bar) / BEND_PX)
        } else if x > w - BEND_PX {
            self.next * (1.0 - (w - x) / BEND_PX)
        } else {
            0.0
        }
    }
}

/// Longest black run beside the mark that [`trim_bar`] takes away, pixels.
const TRIM_PX: usize = 20;

/// The mark (black, from pixel 0 to about `bar`) is as wide on every row, and the margin
/// beside it white; but now and then a burst of noise or a fade draws a few rows' black
/// a little past its edges (the received tone stays low for a moment). Where a row's
/// black runs on from the mark's edge into the white margin and stops short of where
/// the margin ends (a frame line, or [`TRIM_PX`]), that run is drawn as the margin is on
/// most rows. A run that reaches further (a chart line meeting the mark) is left.
fn trim_bar(p: &mut Picture, bar: f64) {
    let w = p.width;
    if w == 0 {
        return;
    }
    let h = p.rows.min(p.height).min(p.px.len() / w);
    if !p.grey || h < 16 || bar < 4.0 || (bar as usize) + TRIM_PX + 2 >= w / 2 {
        return;
    }
    let px = &mut p.px;
    let med = |x: usize, px: &Vec<u8>| -> u8 {
        let mut v: Vec<u8> = (0..h).map(|y| px[y * w + x]).collect();
        v.sort_unstable();
        v[h / 2]
    };
    // The mark's last black column, and the margin either side.
    let mut r = (bar / 2.0) as usize;
    if med(r, px) >= 100 {
        return;
    }
    while r + 1 < w / 2 && med(r + 1, px) < 100 {
        r += 1;
    }
    let right: Vec<u8> = (r + 1..=r + TRIM_PX).map(|x| med(x, px)).collect();
    let left: Vec<u8> = (w - TRIM_PX..w).map(|x| med(x, px)).collect();
    // White margin up to a frame line, if there is one that close.
    let gap_r = right.iter().take_while(|&&v| v >= 128).count();
    let gap_l = if med(0, px) < 100 { left.iter().rev().take_while(|&&v| v >= 128).count() } else { 0 };
    for y in 0..h {
        let row = &mut px[y * w..(y + 1) * w];
        if gap_r >= 4 {
            let n = (0..=TRIM_PX).take_while(|&i| row[r + 1 + i] < 128).count();
            if n >= 2 && n < gap_r {
                row[r + 1..r + 1 + n].copy_from_slice(&right[..n]);
            }
        }
        if gap_l >= 4 {
            let n = (0..=TRIM_PX).take_while(|&i| row[w - 1 - i] < 128).count();
            if n >= 2 && n < gap_l {
                row[w - n..].copy_from_slice(&left[TRIM_PX - n..]);
            }
        }
    }
}

/// [`row`], with the mark's edges each put on their own column ([`Bend`]).
fn row_bent(lv: &[u16], base: f64, start: f64, period: f64, w: usize, bend: Bend) -> Vec<u8> {
    let mut out = Vec::with_capacity(w);
    let start = start - base;
    let px = period / w as f64;
    for x in 0..w {
        // The level is already smoothed over about a pixel: read it at the pixel's middle.
        let t = start + (x as f64 + 0.5) * px + bend.at(x as f64 + 0.5, w as f64);
        let i = t.floor();
        let f = t - i;
        let get = |k: f64| if k >= 0.0 && (k as usize) < lv.len() { lv[k as usize] as f64 } else { 0.0 };
        let v = get(i) * (1.0 - f) + get(i + 1.0) * f;
        let g = (v / 257.0).round().clamp(0.0, 255.0) as u8;
        out.push(g);
    }
    out
}

/// A finished chart's levels and timing, to draw it again with the slant and position
/// set by hand.
#[derive(Clone)]
pub struct FaxRaw {
    lv: Vec<u16>,
    /// Each row's start in `lv`.
    starts: Vec<f64>,
    /// Rows drawn in two parts: (row, pixel, start of the rest).
    splits: Vec<(usize, usize, f64)>,
    /// Each row's line length against `period`, steps (see `Rx::dp`).
    dp: Vec<f64>,
    /// Each row's mark edges (see [`Bend`]).
    bends: Vec<Bend>,
    period: f64,
    nominal: f64,
    /// Steps a second.
    rate: f32,
    pub pic: Picture,
}

const RAW_MAGIC: &[u8; 8] = b"QLFAXRW1";

impl FaxRaw {
    /// The levels and timing as a file (to look into a chart that came out badly).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(64 + self.starts.len() * 8 + self.lv.len() * 2);
        b.extend_from_slice(RAW_MAGIC);
        let name = self.pic.mode.short.as_bytes();
        b.push(name.len() as u8);
        b.extend_from_slice(name);
        b.extend_from_slice(&self.rate.to_le_bytes());
        b.extend_from_slice(&self.period.to_le_bytes());
        b.extend_from_slice(&self.nominal.to_le_bytes());
        b.extend_from_slice(&self.pic.clock_ppm.to_le_bytes());
        b.extend_from_slice(&self.pic.sync_ok.to_le_bytes());
        b.extend_from_slice(&(self.starts.len() as u32).to_le_bytes());
        for s in &self.starts {
            b.extend_from_slice(&s.to_le_bytes());
        }
        b.extend_from_slice(&(self.lv.len() as u32).to_le_bytes());
        for v in &self.lv {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&(self.splits.len() as u32).to_le_bytes());
        for &(y, x, st) in &self.splits {
            b.extend_from_slice(&(y as u32).to_le_bytes());
            b.extend_from_slice(&(x as u32).to_le_bytes());
            b.extend_from_slice(&st.to_le_bytes());
        }
        b.extend_from_slice(&(self.dp.len() as u32).to_le_bytes());
        for d in &self.dp {
            b.extend_from_slice(&d.to_le_bytes());
        }
        b.extend_from_slice(&(self.bends.len() as u32).to_le_bytes());
        for e in &self.bends {
            for v in [e.left, e.right, e.next, e.bar] {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Option<FaxRaw> {
        let mut at = 0usize;
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = b.get(at..at + n)?;
            at += n;
            Some(s)
        };
        if take(8)? != RAW_MAGIC {
            return None;
        }
        let n = take(1)?[0] as usize;
        let name = std::str::from_utf8(take(n)?).ok()?.to_string();
        let mode = modes::FAX_MODES.iter().find(|m| m.short == name)?;
        let f32_ = |s: &[u8]| f32::from_le_bytes(s.try_into().unwrap());
        let f64_ = |s: &[u8]| f64::from_le_bytes(s.try_into().unwrap());
        let u32_ = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap()) as usize;
        let rate = f32_(take(4)?);
        let period = f64_(take(8)?);
        let nominal = f64_(take(8)?);
        let ppm = f32_(take(4)?);
        let sync = f32_(take(4)?);
        let ns = u32_(take(4)?);
        let starts = take(ns * 8)?.chunks(8).map(f64_).collect::<Vec<_>>();
        let nl = u32_(take(4)?);
        let lv = take(nl * 2)?.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>();
        // Files from before splits were kept have none.
        let mut splits = Vec::new();
        if let Some(c) = take(4) {
            for _ in 0..u32_(c) {
                let (Some(y), Some(x), Some(st)) = (take(4), take(4), take(8)) else { break };
                splits.push((u32_(y), u32_(x), f64_(st)));
            }
        }
        // Files from before rows had their own length have none.
        let mut dp = Vec::new();
        if let Some(c) = take(4) {
            let n = u32_(c);
            if let Some(v) = take(n * 8) {
                dp = v.chunks(8).map(f64_).collect();
            }
        }
        dp.resize(starts.len(), 0.0);
        // And from before the mark's edges were kept.
        let mut bends = Vec::new();
        if let Some(c) = take(4) {
            let n = u32_(c);
            if let Some(v) = take(n * 32) {
                bends = v.chunks(32).map(|c| Bend { left: f64_(&c[..8]), right: f64_(&c[8..16]), next: f64_(&c[16..24]), bar: f64_(&c[24..]) }).collect();
            }
        }
        bends.resize(starts.len(), Bend::default());
        let mut pic = Picture::new(mode);
        pic.clock_ppm = ppm;
        pic.sync_ok = sync;
        pic.rows = starts.len();
        pic.height = pic.rows;
        let mut raw = FaxRaw { lv, starts, splits, dp, bends, period, nominal, rate, pic };
        raw.pic = raw.render(0.0, 0.0);
        raw.pic.clock_ppm = ppm;
        Some(raw)
    }

    /// The levels as received (0 black ..= 65535 white) and steps a second.
    pub fn levels(&self) -> (&[u16], f32) {
        (&self.lv, self.rate)
    }

    /// Only the final pass again, on the rows as they were placed.
    pub fn retidy(&self) -> Option<Picture> {
        let mut d = FaxDecoder::new(self.rate, 1.0);
        d.lv = self.lv.clone();
        let mut pic = self.pic.clone();
        let a = *self.starts.first()?;
        d.rx = Some(Rx { a, period: self.period, nominal: self.nominal, pic: pic.clone(), starts: self.starts.clone(), mark: None, probe_from: 0, splits: Vec::new(), dp: Vec::new(), bends: Vec::new(), phased: false });
        let (m, _) = d.probe(0)?;
        let mut rx = d.rx.take()?;
        rx.mark = Some(m);
        if !d.tidy(&mut rx) {
            return None;
        }
        pic.px.clear();
        for (y, &st) in rx.starts.iter().enumerate() {
            let split = rx.splits.iter().find(|q| q.0 == y).map(|q| (q.1, q.2));
            let per = rx.period + rx.dp.get(y).copied().unwrap_or(0.0);
            let bend = rx.bends.get(y).copied().unwrap_or_default();
            pic.px.extend(row_split(&d.lv, 0.0, st, split, per, pic.width, bend));
        }
        if let Some(b) = rx.bends.first().filter(|b| b.bar > 0.0) {
            trim_bar(&mut pic, b.bar);
        }
        Some(pic)
    }

    /// Follow the chart's mark through it again, from its first line as it was placed.
    pub fn redecode(&self) -> Option<(Picture, FaxRaw)> {
        let mut d = FaxDecoder::new(self.rate, 1.0);
        d.lv = self.lv.clone();
        let mut pic = Picture::new(self.pic.mode);
        pic.clock_ppm = self.pic.clock_ppm;
        pic.sync_ok = self.pic.sync_ok;
        let a = *self.starts.first()?;
        d.rx = Some(Rx { a, period: self.period, nominal: self.nominal, pic, starts: Vec::new(), mark: None, probe_from: 0, splits: Vec::new(), dp: Vec::new(), bends: Vec::new(), phased: self.pic.sync_ok > 0.0 });
        d.state = State::Image;
        let mut ev = Vec::new();
        d.draw(&mut ev);
        d.finish()
    }

    /// Draw again with the line period changed by `ppm` (about the middle line) and moved
    /// `shift_px` pixels to the right.
    pub fn render(&self, ppm: f64, shift_px: f64) -> Picture {
        let mut p = self.pic.clone();
        let period = self.period * (1.0 + ppm * 1e-6);
        let mid = p.rows as f64 / 2.0;
        let shift = shift_px * period / p.width as f64;
        p.px.clear();
        for (y, &s) in self.starts.iter().enumerate().take(p.rows) {
            let adj = |s: f64| s + (period - self.period) * (y as f64 - mid) - shift;
            let split = self.splits.iter().find(|q| q.0 == y).map(|q| (q.1, adj(q.2)));
            let per = period + self.dp.get(y).copied().unwrap_or(0.0);
            let bend = self.bends.get(y).copied().unwrap_or_default();
            p.px.extend(row_split(&self.lv, 0.0, adj(s), split, per, p.width, bend));
        }
        // As placed: the margin beside the mark tidied (not once moved by hand).
        if let (Some(b), true) = (self.bends.first().filter(|b| b.bar > 0.0), ppm == 0.0 && shift_px == 0.0) {
            trim_bar(&mut p, b.bar);
        }
        p.clock_ppm = ((period / self.nominal - 1.0) * 1e6) as f32;
        p
    }
}

/// Test signal options.
#[derive(Clone, Copy, Debug)]
pub struct FaxOptions {
    pub lpm: u32,
    pub ioc: u32,
    /// Start tone, phasing and stop tone (else the chart lines alone).
    pub apt: bool,
    /// Phasing lines.
    pub phasing: usize,
    /// The sender's clock error, ppm: positive makes every line longer.
    pub clock_ppm: f64,
}

impl Default for FaxOptions {
    fn default() -> Self {
        FaxOptions { lpm: 120, ioc: 576, apt: true, phasing: 60, clock_ppm: 0.0 }
    }
}

/// A grey chart (`w` levels 0..=255 a row) to audio at `rate`.
pub fn encode(rows: &[Vec<u8>], rate: u32, o: &FaxOptions) -> Vec<f32> {
    let fs = rate as f64;
    let line_s = 60.0 / o.lpm as f64 * (1.0 + o.clock_ppm * 1e-6);
    let mut out = Vec::new();
    let mut phase = 0.0f64;
    let mut t = 0.0f64;
    // Level 0..1 as a function of time within a section.
    let mut section = |dur: f64, f: &dyn Fn(f64) -> f64, out: &mut Vec<f32>| {
        let end = t + dur;
        while (out.len() as f64) < end * fs {
            let tt = out.len() as f64 / fs - t;
            let hz = BLACK_HZ as f64 + f(tt).clamp(0.0, 1.0) * (WHITE_HZ - BLACK_HZ) as f64;
            phase += 2.0 * PI * hz / fs;
            out.push((0.5 * phase.sin()) as f32);
        }
        t = end;
    };
    let alt = |hz: f64| move |tt: f64| if (tt * hz * 2.0).floor() as i64 % 2 == 0 { 1.0 } else { 0.0 };
    if o.apt {
        let start = if o.ioc == 288 { START_288_HZ } else { START_576_HZ } as f64;
        section(5.0, &alt(start), &mut out);
        section(line_s * o.phasing as f64, &|tt| if (tt / line_s).fract() < PULSE { 1.0 } else { 0.0 }, &mut out);
    }
    let n = rows.len();
    let rows_ref = rows;
    section(
        line_s * n as f64,
        &|tt| {
            let y = ((tt / line_s) as usize).min(n - 1);
            let r = &rows_ref[y];
            let x = (((tt / line_s).fract() * r.len() as f64) as usize).min(r.len() - 1);
            r[x] as f64 / 255.0
        },
        &mut out,
    );
    if o.apt {
        section(5.0, &alt(STOP_HZ as f64), &mut out);
        section(10.0, &|_| 0.0, &mut out);
    }
    out
}

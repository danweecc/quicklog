//! Receive without a header: record the signal, then find the mode, line timing and
//! mistuning from the whole recording at once.
//!
//! For weak signals, where the VIS header (or the start of the picture) was not heard.
//! Every line's sync pulse is too faint to find on its own, but the pulses come one line
//! period apart for hundreds of lines, so:
//!
//! 1. The audio is reduced to a sync likeness per millisecond (how close to 1200 Hz,
//!    scored as a pulse of the mode's sync length followed by no sync), for a few trial
//!    mistunings.
//! 2. The mode is the one whose line period (and multiples of it) the likeness repeats at
//!    most strongly: an autocorrelation at a handful of lags per mode, which a clock that
//!    is off by a little does not upset.
//! 3. The exact period and the phase come from folding the whole recording at trial
//!    periods around that: the sum of every line's sync likeness peaks where all the
//!    lines agree.
//! 4. The picture is where the folded syncs are present; its lines are read with that
//!    timing, refined by whichever syncs can be found line by line.

use crate::decode::{Decoder, Raw};
use crate::demod::{Demod, C};
use crate::modes::{Mode, MODES};
use crate::picture::Picture;
use crate::tone::ToneEnergy;
use crate::SYNC_HZ;

/// Longest recording kept, s (the longest mode, PD 290, is under 5 minutes).
pub const MAX_S: f64 = 330.0;
/// Trial mistunings, Hz.
const OFFSETS: [f32; 7] = [-150.0, -100.0, -50.0, 0.0, 50.0, 100.0, 150.0];
/// Clock error searched, relative.
const MAX_CLOCK: f64 = 0.006;
/// Lags (multiples of the line period) used to score a mode.
const LAGS: usize = 6;

/// The signal recorded so far, as the demodulator's phase steps.
pub struct Recorder {
    demod: Demod,
    steps: Vec<C>,
    /// The filtered samples the steps came from (same index).
    z: Vec<C>,
    audio_rate: u32,
    /// Steps ever added (so a position stays valid as old steps are dropped).
    total: u64,
}

/// What was found in a recording.
#[derive(Debug, Clone)]
pub struct Found {
    pub mode: &'static Mode,
    pub offset_hz: f32,
    /// How strongly the line period stood out (about 0 for noise; above 0.3 is clear).
    pub score: f32,
}

impl Recorder {
    pub fn new(audio_rate: u32) -> Recorder {
        let mut demod = Demod::new(audio_rate);
        demod.z_out = Some(Vec::new());
        Recorder { demod, steps: Vec::new(), z: Vec::new(), audio_rate, total: 0 }
    }

    pub fn audio_rate(&self) -> u32 {
        self.audio_rate
    }

    /// Add audio; past MAX_S the oldest is dropped.
    pub fn feed(&mut self, audio: &[f32]) {
        let mut out = Vec::new();
        self.demod.feed(audio, &mut out);
        let z = std::mem::take(self.demod.z_out.as_mut().unwrap());
        self.push(&out, &z);
    }

    /// Add steps and filtered samples already demodulated (a [`Decoder`] at the same
    /// audio rate: see [`Decoder::last_steps`]), so the audio is not demodulated twice.
    pub fn push(&mut self, steps: &[C], z: &[C]) {
        self.steps.extend_from_slice(steps);
        self.z.extend_from_slice(z);
        self.z.resize(self.steps.len(), C::default());
        self.total += steps.len() as u64;
        let max = (MAX_S * self.demod.rate as f64) as usize;
        if self.steps.len() > max + self.demod.rate as usize * 10 {
            let n = self.steps.len() - max;
            self.steps.drain(..n);
            self.z.drain(..n);
        }
    }

    /// The recorded phase steps, oldest first (e.g. for [`crate::wefax::FaxDecoder`]).
    pub fn steps(&self) -> &[C] {
        &self.steps
    }

    /// Steps per second, and [`Demod::scale`].
    pub fn step_rate(&self) -> (f32, f32) {
        (self.demod.rate, self.demod.scale())
    }

    /// Seconds recorded.
    pub fn seconds(&self) -> f64 {
        self.steps.len() as f64 / self.demod.rate as f64
    }

    /// A copy of what is recorded, to decode on another thread.
    pub fn snapshot(&self) -> Recorder {
        self.snapshot_from(0)
    }

    /// Where the recording is now, for [`Recorder::snapshot_from`].
    pub fn position(&self) -> u64 {
        self.total
    }

    /// A copy of what was recorded since `position` (as much of it as is still kept).
    pub fn snapshot_from(&self, position: u64) -> Recorder {
        let first = self.total - self.steps.len() as u64;
        let skip = position.saturating_sub(first).min(self.steps.len() as u64) as usize;
        let steps = self.steps[skip..].to_vec();
        let z = self.z[skip..].to_vec();
        Recorder { demod: Demod::new(self.audio_rate), total: steps.len() as u64, steps, z, audio_rate: self.audio_rate }
    }

    /// The last `secs` of the recording as plain audio (rebuilt from the filtered signal,
    /// so only the SSTV band, at the filtered rate), to save beside a picture and decode
    /// again later. Returns (rate, samples).
    pub fn audio(&self, secs: f64) -> (u32, Vec<f32>) {
        let rate = self.demod.rate as f64;
        let n = ((secs * rate) as usize).min(self.z.len());
        let first = self.total - self.z.len() as u64 + (self.z.len() - n) as u64;
        let w = 2.0 * std::f64::consts::PI * crate::demod::CENTER_HZ as f64 / rate;
        let peak = self.z[self.z.len() - n..].iter().map(|c| c.re.hypot(c.im)).fold(0.0f32, f32::max).max(1e-9);
        let gain = 0.7 / peak;
        let out = self.z[self.z.len() - n..]
            .iter()
            .enumerate()
            .map(|(i, c)| {
                // Phase from the absolute sample count modulo the period keeps it exact.
                let t = ((first + i as u64) as f64 * w) % (2.0 * std::f64::consts::PI);
                let (s, co) = t.sin_cos();
                gain * (c.re * co as f32 - c.im * s as f32)
            })
            .collect();
        (rate.round() as u32, out)
    }

    pub fn clear(&mut self) {
        self.steps.clear();
        self.z.clear();
    }

    /// The recording is a WeFax chart, not an SSTV picture: its line rate (see
    /// [`crate::wefax::line_rate`]).
    pub fn fax(&self) -> Option<crate::wefax::LineRate> {
        self.line_rate().filter(|l| l.is_fax())
    }

    /// [`crate::wefax::line_rate`] of the recording, chart or not.
    pub fn line_rate(&self) -> Option<crate::wefax::LineRate> {
        crate::wefax::line_rate(&self.steps, self.demod.rate, self.demod.scale())
    }

    /// Find the mode (or use `mode`) and decode the picture in the recording. With no
    /// mode given, a WeFax chart gives nothing (its lines can pass for a weak SSTV
    /// picture, Robot 36 most often).
    pub fn decode(&self, mode: Option<&'static Mode>) -> Option<(Picture, Raw, Found)> {
        if mode.is_none() && self.fax().is_some() {
            return None;
        }
        let rate = self.demod.rate as f64;
        let per_bin = (rate * 0.001).round().max(1.0) as usize;
        let bin_s = per_bin as f64 / rate;
        if self.z.len() / per_bin < 2000 {
            return None;
        }
        let lens = |m: &Mode| ((m.sync().1 / bin_s).round() as usize).max(2);
        let srate = self.demod.rate;
        let pulses_at = |off: f32, len: usize| tone_pulses(&ToneEnergy::new(&self.z, SYNC_HZ + off, srate), per_bin, len);
        // 1-2: mode, mistuning and rough period.
        let modes: Vec<&'static Mode> = match mode {
            Some(m) => vec![m],
            None => MODES.iter().collect(),
        };
        let mut best: Option<(f32, &'static Mode, f32, f64)> = None;
        for &off in &OFFSETS {
            let te = ToneEnergy::new(&self.z, SYNC_HZ + off, srate);
            let mut by_len: Vec<(usize, Vec<f32>)> = Vec::new();
            for &m in &modes {
                let len = lens(m);
                if !by_len.iter().any(|(l, _)| *l == len) {
                    by_len.push((len, tone_pulses(&te, per_bin, len)));
                }
                let s = &by_len.iter().find(|(l, _)| *l == len).unwrap().1;
                let p0 = m.line_s() / bin_s;
                if let Some((score, p)) = period_score(s, p0) {
                    if best.is_none_or(|b| score > b.0) {
                        best = Some((score, m, off, p));
                    }
                }
            }
        }
        let (score, mut mode, off, mut p) = best?;
        // A period that is a whole number of lines of a shorter mode, where the signal
        // also repeats at that shorter period, is that mode (Robot 36 lines five at a
        // time look like PD 180).
        if modes.len() > 1 {
            let len = ((mode.sync().1 / bin_s).round() as usize).max(2);
            let s = pulses_at(off, len);
            let at = |lag: f64| -> f64 { (-1..=1).map(|d| autocorr(&s, (lag.round() as i64 + d).max(1) as usize)).fold(f64::MIN, f64::max) };
            let full = at(p);
            for k in (2..=6).rev() {
                let Some(&short) = modes.iter().find(|m| (m.line_s() / bin_s * k as f64 - p).abs() < 0.008 * p) else { continue };
                if at(p / k as f64) > 0.5 * full {
                    let len = ((short.sync().1 / bin_s).round() as usize).max(2);
                    if let Some((_, q)) = period_score(&pulses_at(off, len), short.line_s() / bin_s) {
                        mode = short;
                        p = q;
                    }
                    break;
                }
            }
        }
        // 3: fold at trial periods near p for the phase and the exact period.
        let len = ((mode.sync().1 / bin_s).round() as usize).max(2);
        let s = pulses_at(off, len);
        let lines_in = s.len() as f64 / p;
        let (mut per, mut phase) = (p, 0.0);
        let mut span = 1.5;
        let mut step = (0.25 * len as f64 / lines_in).max(1e-4);
        for _ in 0..3 {
            let mut top = f32::MIN;
            let mut k = -span;
            let centre = per;
            while k <= span {
                let trial = centre + k;
                let (v, ph) = fold(&s, trial);
                if v > top {
                    top = v;
                    per = trial;
                    phase = ph;
                }
                k += step;
            }
            span = 2.0 * step;
            step /= 8.0;
        }
        let sync_at = mode.sync().0 / bin_s;
        // 4: where the picture is: lines whose sync is there, smoothed over a few lines.
        let s = pulses_at(off, len);
        let n_lines = ((s.len() as f64 - phase) / per).floor().max(0.0) as usize;
        let at_line = |n: usize| -> f32 {
            let i = (phase + per * n as f64).round() as usize;
            s.get(i).copied().unwrap_or(0.0)
        };
        let present: Vec<f32> = (0..n_lines)
            .map(|n| {
                let lo = n.saturating_sub(8);
                let hi = (n + 9).min(n_lines);
                (lo..hi).map(at_line).sum::<f32>() / (hi - lo) as f32
            })
            .collect();
        // Halfway between the level with no picture and with one.
        let mut sorted = present.clone();
        sorted.sort_by(f32::total_cmp);
        let pct = |f: f64| sorted.get(((sorted.len() as f64 - 1.0) * f).round() as usize).copied().unwrap_or(0.0);
        let (floor, top) = (pct(0.1).min(0.0), pct(0.9));
        let thr = 0.5 * (floor + top);
        let on = |v: f32| v > thr;
        // The longest stretch of lines with the sync present.
        let (mut first, mut last, mut run_start) = (0usize, 0usize, None);
        for (n, &v) in present.iter().enumerate() {
            match (on(v), run_start) {
                (true, None) => run_start = Some(n),
                (false, Some(a)) => {
                    if n - a > last - first {
                        (first, last) = (a, n);
                    }
                    run_start = None;
                }
                _ => {}
            }
        }
        if let Some(a) = run_start {
            if n_lines - a > last - first {
                (first, last) = (a, n_lines);
            }
        }
        if last <= first {
            return None;
        }
        // The smoothing blurs the start by a few lines: find it on the lines themselves.
        for _ in 0..8 {
            if first + 1 < last && at_line(first) < thr {
                first += 1;
            } else {
                break;
            }
        }
        for _ in 0..8 {
            if first > 0 && at_line(first - 1) > thr {
                first -= 1;
            } else {
                break;
            }
        }
        // Started before the recording but ended inside it: the stretch is the end of the
        // picture.
        let lines = mode.lines();
        if first <= 2 && last + 3 < n_lines && last - first < lines {
            first = last.saturating_sub(lines);
        }
        // Line start (not sync start) of the first line, in steps; a line whose start
        // came before the recording is left out.
        let mut a_bins = phase + per * first as f64 - sync_at;
        while a_bins < 0.0 {
            a_bins += per;
        }
        let a = a_bins * per_bin as f64;
        let b = per * per_bin as f64;
        // The mistuning, from the middle of every sync pulse in the picture at once (the
        // demodulator's steps add up, noise averaging out).
        let mut sum = C::default();
        for n in first..last {
            let t = (phase + per * n as f64) * per_bin as f64;
            let lo = (t + 0.2 * len as f64 * per_bin as f64) as usize;
            let hi = ((t + 0.8 * len as f64 * per_bin as f64) as usize).min(self.steps.len());
            for &c in self.steps.get(lo..hi).unwrap_or(&[]) {
                sum = sum.add(c);
            }
        }
        let offset_hz = crate::demod::freq(&[sum], self.demod.scale()).map(|f| f - SYNC_HZ).filter(|f| f.abs() < 300.0).unwrap_or(off);
        // Keep a second before the picture; the decoder reads from `a`.
        let (pic, raw) = Decoder::offline(self.audio_rate, self.steps.clone(), self.z.clone(), mode, a, b, offset_hz)?;
        Some((pic, raw, Found { mode, offset_hz, score }))
    }
}

/// Sync pulse score at the start of each millisecond bin (`per_bin` samples) for a
/// pulse `len` bins long: see [`ToneEnergy::pulse`].
fn tone_pulses(te: &ToneEnergy, per_bin: usize, len: usize) -> Vec<f32> {
    let n = (te.len() / per_bin).saturating_sub(2 * len);
    (0..n).map(|i| te.pulse(i * per_bin, len * per_bin)).collect()
}

/// How strongly `s` repeats at multiples of a period near `p0` bins, and that period.
/// Repeats at half periods count against it (so a mode with twice the line of the real
/// one does not win).
fn period_score(s: &[f32], p0: f64) -> Option<(f32, f64)> {
    let energy: f64 = s.iter().map(|&v| (v as f64) * (v as f64)).sum();
    if energy <= 0.0 || (s.len() as f64) < 3.0 * p0 {
        return None;
    }
    let ac = |lag: usize| autocorr(s, lag);
    let lags = LAGS.min((s.len() as f64 / p0 / 2.0) as usize).max(1);
    let dev = (p0 * MAX_CLOCK).ceil() as i64;
    let mut best = (f64::MIN, p0);
    for d in -dev..=dev {
        let p = p0 + d as f64;
        let mut v = 0.0;
        for k in 1..=lags {
            v += ac((p * k as f64).round() as usize) - ac((p * (k as f64 - 0.5)).round() as usize);
        }
        v /= lags as f64 * energy;
        if v > best.0 {
            best = (v, p);
        }
    }
    Some((best.0 as f32, best.1))
}

/// Sum of s[i] s[i + lag], scaled up for the part of `s` that has no partner.
fn autocorr(s: &[f32], lag: usize) -> f64 {
    if lag >= s.len() {
        return 0.0;
    }
    let n = s.len() - lag;
    let acc: f64 = s[..n].iter().zip(&s[lag..]).map(|(a, b)| *a as f64 * *b as f64).sum();
    acc * s.len() as f64 / n as f64
}

/// Fold `s` at period `p` bins: the best phase's mean pulse score, and that phase (bins
/// after the start of `s`, to a fraction of a bin).
fn fold(s: &[f32], p: f64) -> (f32, f64) {
    let (h, n) = fold_hist(s, p);
    let bins = h.len();
    let (mut best, mut at) = (f32::MIN, 0usize);
    for k in 0..bins {
        if h[k] > best {
            best = h[k];
            at = k;
        }
    }
    // Between bins: the top of a parabola through the peak and its neighbours.
    let (l, r) = (h[(at + bins - 1) % bins], h[(at + 1) % bins]);
    let den = l - 2.0 * best + r;
    let frac = if den < 0.0 { (0.5 * (l - r) / den).clamp(-0.5, 0.5) } else { 0.0 };
    (best / n, (at as f64 + frac as f64).rem_euclid(p))
}

/// Pulse scores summed by phase within the period (each spread over the two nearest phase
/// bins), and the number of periods.
fn fold_hist(s: &[f32], p: f64) -> (Vec<f32>, f32) {
    let bins = p.ceil() as usize;
    let mut h = vec![0.0f32; bins + 1];
    let inv = 1.0 / p;
    for (j, &v) in s.iter().enumerate() {
        let x = j as f64;
        let ph = x - (x * inv).floor() * p;
        let k = ph.floor() as usize;
        let fr = (ph - k as f64) as f32;
        h[k.min(bins)] += v * (1.0 - fr);
        h[(k + 1).min(bins)] += v * fr;
    }
    // The last bin is the same phase as the first.
    let wrap = h.pop().unwrap();
    h[0] += wrap;
    (h, (s.len() as f64 / p).max(1.0) as f32)
}

/// Line timing of a picture coming in, from all its sync pulses at once (for when the
/// signal is too weak to pick out single sync pulses). `steps[0]` is absolute step
/// `first`; line 0 starts near `a` and lines are near `b` steps long. Returns the line 0
/// start and the line length (steps) and how clearly the syncs stand out from noise
/// (standard deviations of the fold; above 6 is clear).
pub(crate) fn fold_timing(z: &[C], first: f64, rate: f32, mode: &Mode, offset: f32, a: f64, b: f64) -> Option<(f64, f64, f32)> {
    let per_bin = (rate as f64 * 0.001).round().max(1.0) as usize;
    let bin_s = per_bin as f64 / rate as f64;
    // From line 0 on.
    let skip = ((a - first).max(0.0) as usize / per_bin) * per_bin;
    let start = first + skip as f64;
    let len = ((mode.sync().1 / bin_s).round() as usize).max(2);
    let s = tone_pulses(&ToneEnergy::new(&z[skip.min(z.len())..], SYNC_HZ + offset, rate), per_bin, len);
    let p0 = b / per_bin as f64;
    if (s.len() as f64) < 4.0 * p0 {
        return None;
    }
    let lines_in = s.len() as f64 / p0;
    let (mut per, mut phase, mut top) = (p0, 0.0, f32::MIN);
    let mut span = 0.004 * p0;
    let mut step = (0.25 * len as f64 / lines_in).max(1e-4);
    for _ in 0..3 {
        let centre = per;
        let mut k = -span;
        while k <= span {
            let (v, ph) = fold(&s, centre + k);
            if v > top {
                top = v;
                per = centre + k;
                phase = ph;
            }
            k += step;
        }
        span = 2.0 * step;
        step /= 8.0;
    }
    // How far the peak stands above the rest of the fold.
    let (h, n) = fold_hist(&s, per);
    let mean = h.iter().sum::<f32>() / h.len() as f32;
    let sd = (h.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / h.len() as f32).sqrt().max(1e-6);
    let clear = (top * n - mean) / sd;
    // Line start whose sync sits at `phase`, the one nearest `a`.
    let sync_at = mode.sync().0 / bin_s;
    let b_steps = per * per_bin as f64;
    let t0 = start + (phase - sync_at) * per_bin as f64;
    let j = ((a - t0) / b_steps).round();
    Some((t0 + j * b_steps, b_steps, clear))
}

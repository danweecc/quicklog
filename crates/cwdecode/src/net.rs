//! The neural signal layer: a small CTC network (trained in `nn/cwnet.py`) that reads
//! characters straight from the 1 kHz baseband, run here in plain Rust (no ML runtime, so
//! it builds the same everywhere).
//!
//! Features: power in 17 bins across ±125 Hz every 4 ms (32 ms Hann window), in log units
//! above the noise floor. Network: three 3×3 convolutions (time and frequency halved by
//! the second: 8 ms frames), a projection, two bidirectional GRU layers, and one output per
//! character class (0 = CTC blank, then [`ALPHA`]).

use crate::dsp::C32;
use std::sync::OnceLock;

/// The classes after the blank.
pub const ALPHA: &str = " abcdefghijklmnopqrstuvwxyz0123456789/?=+.,-";
pub const CLASSES: usize = 44;
/// Baseband samples per feature frame (4 ms), and feature frames per network frame.
pub const HOP: usize = 4;
pub const BINS: usize = 17;
const WIN: usize = 32;
const NFFT: usize = 64;
/// Frequency bins after the second convolution.
const Q: usize = 9;

pub struct Weights {
    conv: [(Vec<f32>, Vec<f32>, usize, usize); 3],
    proj_w: Vec<f32>,
    proj_b: Vec<f32>,
    hidden: usize,
    /// Per layer: forward and reverse (w_ih, w_hh, b_ih, b_hh).
    gru: Vec<[(Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>); 2]>,
    out_w: Vec<f32>,
    out_b: Vec<f32>,
}

/// The model shipped with the decoder (`nn/export.py` of the best trained net).
pub fn weights() -> &'static Weights {
    static W: OnceLock<Weights> = OnceLock::new();
    W.get_or_init(|| Weights::parse(include_bytes!("cwnet.bin")).expect("built-in CW network"))
}

impl Weights {
    pub fn parse(b: &[u8]) -> Option<Weights> {
        if b.get(..4)? != b"CWN1" {
            return None;
        }
        let mut at = 4;
        let mut next = || -> Option<Vec<f32>> {
            let n = u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize;
            at += 4;
            let v = b.get(at..at + 4 * n)?.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
            at += 4 * n;
            Some(v)
        };
        let mut conv = Vec::new();
        for cin in [1usize, 16, 32] {
            let w = next()?;
            let bias = next()?;
            let cout = bias.len();
            if w.len() != cout * cin * 9 {
                return None;
            }
            conv.push((w, bias, cin, cout));
        }
        let proj_w = next()?;
        let proj_b = next()?;
        let hidden = proj_b.len();
        if proj_w.len() != hidden * 32 * Q {
            return None;
        }
        let mut gru = Vec::new();
        for l in 0..2 {
            let inp = if l == 0 { hidden } else { 2 * hidden };
            let mut dir = || -> Option<(Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>)> {
                let d = (next()?, next()?, next()?, next()?);
                (d.0.len() == 3 * hidden * inp && d.1.len() == 3 * hidden * hidden).then_some(d)
            };
            let f = dir()?;
            let r = dir()?;
            gru.push([f, r]);
        }
        let out_w = next()?;
        let out_b = next()?;
        // A model may have one more class, a steady carrier (`~`), read as nothing.
        if !(out_b.len() == CLASSES + 1 || out_b.len() == CLASSES + 2) || out_w.len() != out_b.len() * 2 * hidden {
            return None;
        }
        let conv: [_; 3] = conv.try_into().ok()?;
        Some(Weights { conv, proj_w, proj_b, hidden, gru, out_w, out_b })
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 8];
    let (ca, cb) = (a.chunks_exact(8), b.chunks_exact(8));
    let (ra, rb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) {
        for k in 0..8 {
            s[k] += x[k] * y[k];
        }
    }
    let mut t = s.iter().sum::<f32>();
    for (x, y) in ra.iter().zip(rb) {
        t += x * y;
    }
    t
}

/// Log power of the 17 bins for the frame centred on baseband sample `centre` (the
/// samples `centre - 16 .. centre + 16`), as `torch.stft(center=True)` frames them.
pub struct Stft {
    win: Vec<f32>,
    /// Twiddles per bin and window sample.
    tw: Vec<C32>,
}

impl Default for Stft {
    fn default() -> Self {
        let win: Vec<f32> = (0..WIN).map(|n| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * n as f32 / WIN as f32).cos()).collect();
        let mut tw = Vec::with_capacity(BINS * WIN);
        for b in 0..BINS {
            let k = b as f64 - 8.0;
            for n in 0..WIN {
                let ph = -2.0 * std::f64::consts::PI * k * n as f64 / NFFT as f64;
                tw.push(C32::new(ph.cos() as f32 * win[n], ph.sin() as f32 * win[n]));
            }
        }
        Stft { win, tw }
    }
}

impl Stft {
    /// `x`: the 32 samples of one frame.
    pub fn frame(&self, x: &[C32], out: &mut [f32]) {
        debug_assert_eq!(self.win.len(), x.len());
        for (b, o) in out.iter_mut().enumerate() {
            let tw = &self.tw[b * WIN..(b + 1) * WIN];
            let (mut re, mut im) = (0f32, 0f32);
            for (s, t) in x.iter().zip(tw) {
                re += s.re * t.re - s.im * t.im;
                im += s.re * t.im + s.im * t.re;
            }
            *o = (re * re + im * im + 1e-12).log10();
        }
    }
}

/// Every feature frame of a whole recording (as the trainer computes them, reflect-padded
/// at the ends), log10 power, not yet relative to the floor: `frames × 17`.
pub fn log_power(x: &[C32]) -> Vec<f32> {
    let st = Stft::default();
    let n = x.len();
    let frames = n / HOP + 1;
    let half = NFFT as isize / 2;
    let at = |i: isize| -> C32 {
        // torch's reflect padding by NFFT/2.
        let mut i = i;
        if i < 0 {
            i = -i;
        }
        if i >= n as isize {
            i = 2 * (n as isize - 1) - i;
        }
        x[i.clamp(0, n as isize - 1) as usize]
    };
    let mut out = vec![0f32; frames * BINS];
    let mut buf = vec![C32::default(); WIN];
    for t in 0..frames {
        // The 32-sample window sits in the middle of the 64-sample FFT frame.
        let s = (t * HOP) as isize - half + (NFFT - WIN) as isize / 2;
        for (j, b) in buf.iter_mut().enumerate() {
            *b = at(s + j as isize);
        }
        st.frame(&buf, &mut out[t * BINS..(t + 1) * BINS]);
    }
    out
}

/// The noise floor of log-power cells: their 20th percentile.
pub fn floor(lp: &[f32]) -> f32 {
    if lp.is_empty() {
        return 0.0;
    }
    let mut v = lp.to_vec();
    let k = ((v.len() as f32 * 0.2) as usize).max(1) - 1;
    let (_, m, _) = v.select_nth_unstable_by(k, |a, b| a.total_cmp(b));
    *m
}

/// Run the network over feature frames `lp` (frames × 17, log10 power) given the noise
/// floor; returns log-probabilities, (frames + 1) / 2 rows × (`CLASSES` + 1).
pub fn forward(w: &Weights, lp: &[f32], floor: f32) -> Vec<f32> {
    let t = lp.len() / BINS;
    if t == 0 {
        return Vec::new();
    }
    // Input (1, 17, T), frequency-major like the trainer's (B, 1, 17, T).
    let mut x = vec![0f32; BINS * t];
    for f in 0..t {
        for b in 0..BINS {
            x[b * t + f] = (lp[f * BINS + b] - floor) / 2.0;
        }
    }
    let (h1, q1, t1) = conv3(&x, BINS, t, &w.conv[0], 1);
    let (h2, q2, t2) = conv3(&h1, q1, t1, &w.conv[1], 2);
    let (h3, q3, t3) = conv3(&h2, q2, t2, &w.conv[2], 1);
    debug_assert_eq!(q3, Q);
    let c = w.conv[2].3;
    // (T2, C*Q) rows, then the projection with ReLU.
    let hid = w.hidden;
    let mut feat = vec![0f32; c * Q];
    let mut seq = vec![0f32; t3 * hid];
    for f in 0..t3 {
        for ch in 0..c {
            for q in 0..Q {
                feat[ch * Q + q] = h3[(ch * q3 + q) * t3 + f];
            }
        }
        for o in 0..hid {
            seq[f * hid + o] = (dot(&w.proj_w[o * c * Q..(o + 1) * c * Q], &feat) + w.proj_b[o]).max(0.0);
        }
    }
    let mut cur = seq;
    let mut width = hid;
    for layer in &w.gru {
        let mut next = vec![0f32; t3 * 2 * hid];
        for (d, (wi, wh, bi, bh)) in layer.iter().enumerate() {
            gru(&cur, width, t3, hid, wi, wh, bi, bh, d == 1, &mut next, d * hid);
        }
        cur = next;
        width = 2 * hid;
    }
    let k_all = w.out_b.len();
    let mut out = vec![0f32; t3 * (CLASSES + 1)];
    let mut all = vec![0f32; k_all];
    for f in 0..t3 {
        let h = &cur[f * width..(f + 1) * width];
        for (k, r) in all.iter_mut().enumerate() {
            *r = dot(&w.out_w[k * width..(k + 1) * width], h) + w.out_b[k];
        }
        let m = all.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let s = all.iter().map(|v| (v - m).exp()).sum::<f32>().ln() + m;
        let row = &mut out[f * (CLASSES + 1)..(f + 1) * (CLASSES + 1)];
        for (r, v) in row.iter_mut().zip(&all) {
            *r = v - s;
        }
        if k_all > CLASSES + 1 {
            // The carrier class counts as blank: nothing to show.
            let c = all[CLASSES + 1] - s;
            let b = row[0];
            let mx = b.max(c);
            row[0] = mx + ((b - mx).exp() + (c - mx).exp()).ln();
        }
    }
    out
}

/// 3×3 convolution, padding 1, then ReLU; input (cin, q, t) planes. Stride 1 or 2 in both
/// directions.
fn conv3(x: &[f32], q: usize, t: usize, (w, b, cin, cout): &(Vec<f32>, Vec<f32>, usize, usize), stride: usize) -> (Vec<f32>, usize, usize) {
    let (cin, cout) = (*cin, *cout);
    let qo = (q - 1) / stride + 1;
    let to = (t - 1) / stride + 1;
    let mut y = vec![0f32; cout * qo * to];
    for o in 0..cout {
        let plane = &mut y[o * qo * to..(o + 1) * qo * to];
        plane.iter_mut().for_each(|v| *v = b[o]);
        for i in 0..cin {
            let xi = &x[i * q * t..(i + 1) * q * t];
            for dq in 0..3 {
                for dt in 0..3 {
                    let k = w[((o * cin + i) * 3 + dq) * 3 + dt];
                    if k == 0.0 {
                        continue;
                    }
                    for qq in 0..qo {
                        let sq = (qq * stride + dq) as isize - 1;
                        if sq < 0 || sq >= q as isize {
                            continue;
                        }
                        let src = &xi[sq as usize * t..(sq as usize + 1) * t];
                        let dst = &mut plane[qq * to..(qq + 1) * to];
                        // Output frame f reads input frame f*stride + dt - 1.
                        if stride == 1 {
                            let lo = 1usize.saturating_sub(dt);
                            let hi = (t + 1 - dt).min(to);
                            let sh = dt as isize - 1;
                            for f in lo..hi {
                                dst[f] += k * src[(f as isize + sh) as usize];
                            }
                        } else {
                            for (f, d) in dst.iter_mut().enumerate() {
                                let s = (f * stride + dt) as isize - 1;
                                if s >= 0 && (s as usize) < t {
                                    *d += k * src[s as usize];
                                }
                            }
                        }
                    }
                }
            }
        }
        plane.iter_mut().for_each(|v| *v = v.max(0.0));
    }
    (y, qo, to)
}

/// One GRU direction over the sequence `x` (t × width), writing its output into `out`
/// (t × 2·hid) at column `col`.
#[allow(clippy::too_many_arguments)]
fn gru(x: &[f32], width: usize, t: usize, hid: usize, wi: &[f32], wh: &[f32], bi: &[f32], bh: &[f32], reverse: bool, out: &mut [f32], col: usize) {
    // Input projections for every step first.
    let mut gi = vec![0f32; t * 3 * hid];
    for f in 0..t {
        let xf = &x[f * width..(f + 1) * width];
        for g in 0..3 * hid {
            gi[f * 3 * hid + g] = dot(&wi[g * width..(g + 1) * width], xf) + bi[g];
        }
    }
    let mut h = vec![0f32; hid];
    let mut gh = vec![0f32; 3 * hid];
    for s in 0..t {
        let f = if reverse { t - 1 - s } else { s };
        for (g, v) in gh.iter_mut().enumerate() {
            *v = dot(&wh[g * hid..(g + 1) * hid], &h) + bh[g];
        }
        let a = &gi[f * 3 * hid..(f + 1) * 3 * hid];
        for j in 0..hid {
            let r = sigmoid(a[j] + gh[j]);
            let z = sigmoid(a[hid + j] + gh[hid + j]);
            let n = (a[2 * hid + j] + r * gh[2 * hid + j]).tanh();
            h[j] = (1.0 - z) * n + z * h[j];
        }
        out[f * 2 * hid + col..f * 2 * hid + col + hid].copy_from_slice(&h);
    }
}

fn sigmoid(v: f32) -> f32 {
    1.0 / (1.0 + (-v).exp())
}

/// Log-probabilities for a whole 1 kHz baseband recording, floor from all of it (as
/// `cwnet.py`'s `decode_long` for recordings up to 32 s).
pub fn decode_all(x: &[C32]) -> Vec<f32> {
    let lp = log_power(x);
    forward(weights(), &lp, floor(&lp))
}

/// Seconds of feature history the noise floor is taken over (as long as a training clip).
const FLOOR_S: usize = 16;
/// Network frames per second.
pub const FPS: usize = 125;

/// The network run live: baseband in, final per-frame log-probabilities out. The GRUs
/// read both ways, so each pass covers `ctx` frames before the ones it makes final and
/// `look` after them; a frame is final once `look` frames after it have arrived.
pub struct Stream {
    st: Stft,
    /// Baseband samples from absolute sample `bb_at` on, and whether each was keyed while
    /// we transmitted / while a signal stood out.
    bb: Vec<C32>,
    flags: Vec<u8>,
    bb_at: usize,
    /// Log-power feature frames from absolute frame `lp_at` on (17 each), and their flags.
    lp: Vec<f32>,
    lp_flags: Vec<u8>,
    lp_at: usize,
    /// Feature frames made so far.
    feats: usize,
    /// Network frames made final so far.
    pub done: usize,
    pub ctx: usize,
    pub step: usize,
    pub look: usize,
    /// Frames where no signal stood out are read as blank (the classic decoder's presence).
    pub gate: bool,
}

/// Flag bits per baseband sample.
pub const TX: u8 = 1;
pub const PRESENT: u8 = 2;

impl Default for Stream {
    fn default() -> Self {
        Stream {
            st: Stft::default(),
            bb: Vec::new(),
            flags: Vec::new(),
            bb_at: 0,
            lp: Vec::new(),
            lp_flags: Vec::new(),
            lp_at: 0,
            feats: 0,
            done: 0,
            ctx: crate::knob("NET_CTX", 3.0) as usize * FPS,
            step: (crate::knob("NET_STEP", 1.0) * FPS as f32) as usize,
            look: (crate::knob("NET_LOOK", 2.0) * FPS as f32) as usize,
            gate: crate::knob("NET_GATE", 1.0) > 0.0,
        }
    }
}

/// A row that reads as nothing but blank.
fn blank_row(row: &mut [f32]) {
    row[0] = 0.0;
    row[1..].iter_mut().for_each(|v| *v = -30.0);
}

impl Stream {
    /// One 1 kHz baseband sample with its flags.
    pub fn push(&mut self, x: C32, flags: u8) {
        self.bb.push(x);
        self.flags.push(flags);
        // Feature frame t covers samples 4t-16 .. 4t+16.
        loop {
            let t = self.feats;
            let end = (HOP * t + WIN / 2).max(WIN / 2 + 1);
            if self.bb_at + self.bb.len() < end {
                break;
            }
            let mut buf = [C32::default(); WIN];
            for (j, b) in buf.iter_mut().enumerate() {
                // Reflected at the start, as the trainer pads.
                let i = (HOP * t + j) as isize - (WIN / 2) as isize;
                let i = i.unsigned_abs();
                *b = self.bb[i - self.bb_at];
            }
            let mut f = [0f32; BINS];
            self.st.frame(&buf, &mut f);
            self.lp.extend_from_slice(&f);
            self.lp_flags.push(self.flags[(HOP * t).max(self.bb_at) - self.bb_at]);
            self.feats += 1;
        }
        // Keep a little baseband behind the next frame's window.
        let need = (HOP * self.feats).saturating_sub(WIN);
        if need > self.bb_at + 4096 {
            let cut = need - self.bb_at;
            self.bb.drain(..cut);
            self.flags.drain(..cut);
            self.bb_at += cut;
        }
    }

    /// Network frames that can be made final now.
    pub fn ready(&self) -> bool {
        2 * (self.done + self.step + self.look) <= self.feats
    }

    /// Makes the next frames final (all that are left when `flush`), calling `out` with
    /// each one's log-probabilities. Returns how many.
    pub fn run(&mut self, w: &Weights, flush: bool, mut out: impl FnMut(&mut [f32], u8)) -> usize {
        let have = self.feats / 2;
        let upto = if flush { have } else { (self.done + self.step).min(have.saturating_sub(self.look)) };
        if upto <= self.done {
            return 0;
        }
        let a = self.done.saturating_sub(self.ctx);
        let b = (upto + self.look).min(have);
        let (fa, fb) = (2 * a, (2 * b).min(self.feats));
        let lp = &self.lp[(fa - self.lp_at) * BINS..(fb - self.lp_at) * BINS];
        let from = fb.saturating_sub(FLOOR_S * 250).max(self.lp_at);
        let fl = floor(&self.lp[(from - self.lp_at) * BINS..(fb - self.lp_at) * BINS]);
        let mut rows = forward(w, lp, fl);
        // The network reads a steady carrier as its own class (`~`, read as nothing): the
        // level check is a fallback for a model without it (with the carrier-trained one, on
        // 93 real signals it cost the neural reading 0.163 → 0.166 for no change on carriers).
        let carrier = if w.out_b.len() == CLASSES + 1 || crate::knob("CARRIER_CHECK", 0.0) > 0.0 { self.carrier(fl, self.done, upto) } else { vec![false; upto - self.done] };
        let n = upto - self.done;
        for k in 0..n {
            let f = self.done + k;
            let row = &mut rows[(f - a) * (CLASSES + 1)..(f - a + 1) * (CLASSES + 1)];
            let fl = self.lp_flags[2 * f - self.lp_at] | self.lp_flags[(2 * f + 1).min(self.feats - 1) - self.lp_at];
            if (self.gate && fl & PRESENT == 0) || carrier[k] {
                blank_row(row);
            }
            out(row, fl);
        }
        self.done = upto;
        // Keep what the next pass and the floor need.
        let keep = (2 * self.done.saturating_sub(self.ctx)).min(self.feats.saturating_sub(FLOOR_S * 250));
        if keep > self.lp_at + 2500 {
            let cut = keep - self.lp_at;
            self.lp.drain(..cut * BINS);
            self.lp_flags.drain(..cut);
            self.lp_at += cut;
        }
        n
    }

    /// For network frames `a..b`: a steady carrier is there, which the network would read
    /// as a string of characters. Keyed CW drops to the noise between its elements; a
    /// carrier stays up: over the 3 s around, the centre bins are at least `CARRIER_P10`
    /// (log10) above the floor 90% of the time, and their median 6 dB. On recordings: 99.7%
    /// of 3 s windows on four steady carriers, 1.3% of those on 93 real CW signals (where
    /// a carrier sits in the signal too, or keying overlaps).
    fn carrier(&self, floor: f32, a: usize, b: usize) -> Vec<bool> {
        let p10 = crate::knob("CARRIER_P10", 0.4);
        let on: Vec<f32> = (self.lp_at..self.feats)
            .map(|t| {
                let r = &self.lp[(t - self.lp_at) * BINS..(t - self.lp_at + 1) * BINS];
                (r[7] + r[8] + r[9]) / 3.0 - floor
            })
            .collect();
        let half = 375; // feature frames, 1.5 s
        let mut out = Vec::with_capacity(b - a);
        let mut f = a;
        while f < b {
            let c = 2 * f;
            let lo = c.saturating_sub(half).max(self.lp_at);
            let hi = (c + half).min(self.feats);
            let flag = hi - lo >= half && {
                let mut w = on[lo - self.lp_at..hi - self.lp_at].to_vec();
                let k = w.len() / 10;
                let (_, q, _) = w.select_nth_unstable_by(k, |x, y| x.total_cmp(y));
                let q = *q;
                let m = w.len() / 2;
                let (_, med, _) = w.select_nth_unstable_by(m, |x, y| x.total_cmp(y));
                q > p10 && *med > 0.6
            };
            // Decided every 0.2 s.
            let n = 25.min(b - f);
            out.extend(std::iter::repeat_n(flag, n));
            f += n;
        }
        out
    }
}

//! Synthetic CW in noise, for measuring the decoders.

use crate::dsp::C32;
use crate::morse::pattern_of;
use std::f64::consts::PI;

/// Small deterministic random source (xorshift64*).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    /// Uniform in [0, 1).
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn normal(&mut self) -> f64 {
        let u1 = self.uniform().max(1e-300);
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
    pub fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[(self.uniform() * v.len() as f64) as usize % v.len()]
    }
}

/// How a (simulated) operator sends.
#[derive(Clone, Debug)]
pub struct Fist {
    pub wpm: f64,
    /// Standard deviation of each element and gap, as a fraction of its length.
    pub jitter: f64,
    /// Dah length in dits.
    pub dah: f64,
    /// Character and word gaps are stretched by this (1 = exact).
    pub spacing: f64,
    /// Speed changes by up to ± this fraction at each word.
    pub drift: f64,
    /// Length of the pause a `|` in the text stands for, s (the end of one over and the
    /// start of the next).
    pub pause_s: f64,
}

impl Default for Fist {
    fn default() -> Self {
        Fist { wpm: 25.0, jitter: 0.0, dah: 3.0, spacing: 1.0, drift: 0.0, pause_s: 2.0 }
    }
}

/// Key-down intervals (start, end) in seconds for `text`, starting at `t0`.
pub fn keying(text: &str, fist: &Fist, t0: f64, rng: &mut Rng) -> (Vec<(f64, f64)>, f64) {
    let (k, end) = keying_marked(text, fist, t0, rng);
    (k.into_iter().map(|k| (k.0, k.1)).collect(), end)
}

/// `keying`, with the number of elements of each key's character.
pub fn keying_marked(text: &str, fist: &Fist, t0: f64, rng: &mut Rng) -> (Vec<(f64, f64, usize)>, f64) {
    let mut out = Vec::new();
    let mut t = t0;
    let mut wpm = fist.wpm;
    let jit = |rng: &mut Rng, len: f64| (len * (1.0 + fist.jitter * rng.normal())).max(0.3 * len);
    for word in text.split_whitespace() {
        if word == "|" {
            t += fist.pause_s;
            continue;
        }
        let dit = 1.2 / wpm;
        for (ci, ch) in word.chars().enumerate() {
            if ci > 0 {
                t += jit(rng, 3.0 * dit * fist.spacing);
            }
            let Some(p) = pattern_of(ch) else { continue };
            for (ei, e) in p.chars().enumerate() {
                if ei > 0 {
                    t += jit(rng, dit);
                }
                let len = if e == '-' { fist.dah * dit } else { dit };
                let d = jit(rng, len);
                out.push((t, t + d, p.len()));
                t += d;
            }
        }
        t += jit(rng, 7.0 * dit * fist.spacing);
        wpm = fist.wpm * (1.0 + fist.drift * (2.0 * rng.uniform() - 1.0));
    }
    (out, t)
}

/// One transmitter in a scene.
#[derive(Clone, Debug)]
pub struct Signal {
    pub text: String,
    pub fist: Fist,
    pub freq_hz: f64,
    /// Amplitude (1.0 = the reference for SNR).
    pub amp: f64,
    pub start_s: f64,
    /// QSB: depth in dB and period in s (0 = none).
    pub fade_db: f64,
    pub fade_period_s: f64,
    /// Frequency drift, Hz per second.
    pub drift_hz_s: f64,
    /// Chance that an element of a character of two or more is lost in a fade, and the
    /// amplitude range it is left with (0 = gone).
    pub drop: f64,
    pub drop_amp: (f64, f64),
    /// Semi break-in: after the key has been up this long (s, 0 = never), the transmitter
    /// takes `clip_s` to come on, so that much of the first element is lost.
    pub clip_after_s: f64,
    pub clip_s: f64,
}

impl Signal {
    pub fn new(text: &str, wpm: f64, freq_hz: f64) -> Signal {
        Signal {
            text: text.into(),
            fist: Fist { wpm, ..Default::default() },
            freq_hz,
            amp: 1.0,
            start_s: 1.0,
            fade_db: 0.0,
            fade_period_s: 0.0,
            drift_hz_s: 0.0,
            drop: 0.0,
            drop_amp: (0.0, 0.0),
            clip_after_s: 0.0,
            clip_s: 0.0,
        }
    }
}

/// Render signals plus white noise. SNR is that of an amplitude-1 carrier against the
/// noise in a 500 Hz bandwidth.
pub fn render(signals: &[Signal], rate: u32, snr_db: f64, seed: u64) -> Vec<C32> {
    let mut rng = Rng::new(seed);
    let mut spans = Vec::new();
    let mut end: f64 = 0.0;
    for s in signals {
        let (k, e) = keying_marked(&s.text, &s.fist, s.start_s, &mut rng);
        end = end.max(e);
        // Lost elements from their own generator, so the rest is as without them.
        let mut lose = Rng::new(seed ^ 0x5eed);
        // The first element after a long key-up loses its start (all of it, if shorter).
        let mut last_end = 0.0;
        let k: Vec<(f64, f64, usize)> = k
            .into_iter()
            .filter_map(|(a, b, n)| {
                let gap = a - last_end;
                last_end = b;
                let a = if s.clip_after_s > 0.0 && gap >= s.clip_after_s { a + s.clip_s } else { a };
                (b - a > 0.002).then_some((a, b, n))
            })
            .collect();
        let k: Vec<(f64, f64, f64)> = k
            .into_iter()
            .map(|(a, b, n)| {
                let amp = if s.drop > 0.0 && n >= 2 && lose.uniform() < s.drop { s.drop_amp.0 + (s.drop_amp.1 - s.drop_amp.0) * lose.uniform() } else { 1.0 };
                (a, b, amp)
            })
            .collect();
        spans.push(k);
    }
    let n = ((end + 1.0) * rate as f64) as usize;
    let snr = 10f64.powf(snr_db / 10.0);
    let noise_sd = (rate as f64 / (500.0 * snr) / 2.0).sqrt();
    let mut out: Vec<C32> = (0..n)
        .map(|_| C32::new((noise_sd * rng.normal()) as f32, (noise_sd * rng.normal()) as f32))
        .collect();
    let rise = 0.005; // 5 ms raised-cosine edges
    for (s, keys) in signals.iter().zip(&spans) {
        let mut phase = 0.0f64;
        let mut ki = 0;
        for (i, o) in out.iter_mut().enumerate() {
            let t = i as f64 / rate as f64;
            let f = s.freq_hz + s.drift_hz_s * t;
            phase += 2.0 * PI * f / rate as f64;
            while ki < keys.len() && keys[ki].1 + rise < t {
                ki += 1;
            }
            let Some(&(a, b, key_amp)) = keys.get(ki) else { continue };
            let env = if t < a || t > b + rise {
                0.0
            } else if t < a + rise {
                0.5 - 0.5 * (PI * (t - a) / rise).cos()
            } else if t > b {
                0.5 + 0.5 * (PI * (t - b) / rise).cos()
            } else {
                1.0
            };
            if env == 0.0 {
                continue;
            }
            let fade = if s.fade_db > 0.0 && s.fade_period_s > 0.0 {
                10f64.powf(-s.fade_db / 20.0 * (0.5 - 0.5 * (2.0 * PI * t / s.fade_period_s).cos()))
            } else {
                1.0
            };
            let amp = s.amp * env * fade * key_amp;
            *o += C32::new((amp * phase.cos()) as f32, (amp * phase.sin()) as f32);
        }
    }
    out
}

/// Random ham-style text: CQs, calls, reports, serials, short words.
pub fn ham_text(rng: &mut Rng, words: usize) -> String {
    const WORDS: &[&str] = &[
        "cq", "de", "test", "tu", "5nn", "599", "73", "k", "r", "rst", "ur", "name", "qth", "es", "gm", "ga", "ge",
        "op", "hw", "cpy", "fb", "agn", "pse", "bk", "tnx", "wx", "rig", "ant", "dx", "qrz", "?", "+", "nr",
    ];
    const PFX: &[&str] = &[
        "9v1", "dl", "g", "ja", "k", "w", "ve", "vk", "ua", "sp", "ok", "oh", "f", "i", "ea", "yo", "lz", "ha", "zl",
        "pa", "on", "oz", "sm", "la", "yb", "hl", "bv", "du", "9m2", "e2",
    ];
    let mut out = Vec::new();
    for _ in 0..words {
        let r = rng.uniform();
        let w = if r < 0.35 {
            // callsign
            let mut c = rng.pick(PFX).to_string();
            if !c.chars().last().unwrap().is_ascii_digit() {
                c.push((b'0' + (rng.uniform() * 10.0) as u8) as char);
            }
            for _ in 0..(1 + (rng.uniform() * 3.0) as usize) {
                c.push((b'a' + (rng.uniform() * 26.0) as u8) as char);
            }
            c
        } else if r < 0.45 {
            format!("{}", (rng.uniform() * 2000.0) as u32)
        } else {
            rng.pick(WORDS).to_string()
        };
        out.push(w);
    }
    out.join(" ")
}

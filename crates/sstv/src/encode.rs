//! Picture to audio: the VIS header, then the lines. Phase-continuous FM.

use crate::modes::{Chan, Mode, Seg};
use crate::picture::{rgb_to_ycc, Picture};
use crate::tone;

/// Test-signal impairments (all zero for a clean signal).
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Added to every tone, Hz (mistuning).
    pub offset_hz: f32,
    /// The sender's clock error, ppm: positive makes every element longer.
    pub clock_ppm: f64,
    /// Silence before the header, s.
    pub lead_s: f64,
}

/// The VIS header: leader, break, leader, start bit, 7 code bits LSB first, even parity,
/// stop bit. (frequency, seconds) pairs.
pub fn vis_tones(code: u8) -> Vec<(f32, f64)> {
    let mut v = vec![(1900.0, 0.300), (1200.0, 0.010), (1900.0, 0.300), (1200.0, 0.030)];
    let mut ones = 0;
    for i in 0..7 {
        let bit = (code >> i) & 1 == 1;
        ones += bit as u32;
        v.push((if bit { 1100.0 } else { 1300.0 }, 0.030));
    }
    v.push((if ones % 2 == 1 { 1100.0 } else { 1300.0 }, 0.030));
    v.push((1200.0, 0.030));
    v
}

/// Channel values of picture line `n` (one row, or two for PD), `width` values each.
fn scan_values(p: &Picture, mode: &Mode, n: usize, chan: Chan) -> Vec<f32> {
    let w = mode.width;
    let rows = mode.rows(n, chan);
    let get = |x: usize, y: usize| {
        let [r, g, b] = p.pixel(x, y.min(p.height - 1));
        [r as f32, g as f32, b as f32]
    };
    (0..w)
        .map(|x| {
            let avg = |f: &dyn Fn([f32; 3]) -> f32| {
                let n = rows.len().max(1) as f32;
                rows.clone().map(|y| f(get(x, y))).sum::<f32>() / n
            };
            match chan {
                Chan::R => avg(&|c| c[0]),
                Chan::G => avg(&|c| c[1]),
                Chan::B => avg(&|c| c[2]),
                Chan::Y | Chan::Y2 => avg(&|c| rgb_to_ycc(c[0], c[1], c[2])[0]),
                Chan::Cr => avg(&|c| rgb_to_ycc(c[0], c[1], c[2])[1]),
                Chan::Cb => avg(&|c| rgb_to_ycc(c[0], c[1], c[2])[2]),
            }
        })
        .collect()
}

/// A list of (frequency, seconds) for the whole transmission after the header.
pub fn picture_tones(p: &Picture) -> Vec<(f32, f64)> {
    let mode = p.mode;
    let mut v: Vec<(f32, f64)> = Vec::new();
    let push = |segs: Vec<Seg>, n: usize, v: &mut Vec<(f32, f64)>| {
        for s in segs {
            match s {
                Seg::Tone { hz, s } => v.push((hz, s)),
                Seg::Scan { chan, s } => {
                    let vals = scan_values(p, mode, n, chan);
                    let px = s / vals.len() as f64;
                    v.extend(vals.into_iter().map(|x| (tone(x), px)));
                }
            }
        }
    };
    push(mode.preamble(), 0, &mut v);
    for n in 0..mode.lines() {
        push(mode.segs(n), n, &mut v);
    }
    v
}

/// Synthesize tones. Element boundaries come from the running time, so rounding to
/// samples never accumulates.
pub fn synth(tones: &[(f32, f64)], rate: u32, opt: &Options) -> Vec<f32> {
    let fs = rate as f64;
    let scale = 1.0 + opt.clock_ppm * 1e-6;
    let total: f64 = tones.iter().map(|t| t.1).sum::<f64>() * scale + opt.lead_s;
    let mut out = Vec::with_capacity((total * fs) as usize + 1);
    out.resize((opt.lead_s * fs).round() as usize, 0.0);
    let mut phase = 0.0f64;
    let mut t_end = opt.lead_s;
    for &(hz, s) in tones {
        t_end += s * scale;
        let end = (t_end * fs).round() as usize;
        let dph = 2.0 * std::f64::consts::PI * (hz + opt.offset_hz) as f64 / fs;
        while out.len() < end {
            out.push(phase.sin() as f32);
            phase += dph;
            if phase > 1e6 {
                phase %= 2.0 * std::f64::consts::PI;
            }
        }
    }
    out
}

/// Header and picture as audio at `rate`, amplitude 1.
pub fn encode(p: &Picture, rate: u32, opt: &Options) -> Vec<f32> {
    let mut t = vis_tones(p.mode.vis);
    t.extend(picture_tones(p));
    synth(&t, rate, opt)
}

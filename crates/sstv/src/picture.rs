//! A received (or to-be-sent) picture.

use crate::demod::C;
use crate::modes::{Chan, Mode};

#[derive(Clone, Debug)]
pub struct Picture {
    pub mode: &'static Mode,
    pub width: usize,
    pub height: usize,
    /// The pixels row by row: RGB, 3 bytes a pixel, or for a grey picture (a WeFax
    /// chart) 1 byte a pixel.
    pub px: Vec<u8>,
    /// One byte of grey a pixel (see `px`).
    pub grey: bool,
    /// Rows received so far.
    pub rows: usize,
    /// Mistuning measured from the VIS header, Hz (positive: the signal was high).
    pub offset_hz: f32,
    /// The sender's clock against ours, parts per million (the slant that was corrected).
    pub clock_ppm: f32,
    /// Share of lines whose sync pulse was found, 0..1.
    pub sync_ok: f32,
    /// Reception ended before the last line (signal lost or a new picture began).
    pub cut_short: bool,
    /// Pixel noise measured before smoothing, in levels (0..255 scale; under 10 is clean).
    pub noise: f32,
}

impl Picture {
    pub fn new(mode: &'static Mode) -> Picture {
        Picture {
            mode,
            width: mode.width,
            height: mode.height,
            px: vec![0; mode.width * mode.height * if mode.is_fax() { 1 } else { 3 }],
            grey: mode.is_fax(),
            rows: 0,
            offset_hz: 0.0,
            clock_ppm: 0.0,
            sync_ok: 0.0,
            cut_short: false,
            noise: 0.0,
        }
    }

    /// Bytes a pixel: 1 (grey) or 3 (RGB).
    pub fn channels(&self) -> usize {
        if self.grey { 1 } else { 3 }
    }

    pub fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let i = y * self.width + x;
        if self.grey {
            [self.px[i]; 3]
        } else {
            [self.px[3 * i], self.px[3 * i + 1], self.px[3 * i + 2]]
        }
    }

    pub fn to_rgba(&self) -> Vec<u8> {
        if self.grey {
            self.px.iter().flat_map(|&g| [g, g, g, 255]).collect()
        } else {
            self.px.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect()
        }
    }
}

/// A pixel's brightness this far (levels) from all its neighbours' is noise.
const OUTLIER: f32 = 70.0;

/// How far to smooth (brightness, colour radius in pixels) for a picture with this much
/// noise (see [`Planes::noise`]); `nr` scales it (0: not at all).
pub fn smoothing(noise: f32, nr: f32) -> (usize, usize) {
    let n = noise * nr;
    if n < 12.0 {
        return (0, 0);
    }
    let luma = if n > 110.0 { 2 } else if n > 30.0 { 1 } else { 0 };
    let color = ((n / 15.0).round() as usize).clamp(1, 5);
    (luma, color)
}

/// Per-channel sample planes, turned into RGB a row at a time.
#[derive(Clone)]
pub struct Planes {
    pub width: usize,
    pub height: usize,
    /// R,G,B or Y,Cr,Cb, 0..255.
    pub p: [Vec<f32>; 3],
    pub ycc: bool,
    /// Each pixel's summed phase steps (see [`crate::demod`]), kept so the picture can be
    /// smoothed against noise afterwards ([`Planes::denoise`]). Empty when not kept.
    pub s: [Vec<C>; 3],
    /// Phase steps to Hz ([`crate::demod::Demod::scale`]) and the mistuning removed.
    pub scale: f32,
    pub offset: f32,
}

impl Planes {
    pub fn new(mode: &Mode) -> Planes {
        let n = mode.width * mode.height;
        let ycc = mode.is_ycc();
        let mid = if ycc { 128.0 } else { 0.0 };
        Planes { width: mode.width, height: mode.height, p: [vec![0.0; n], vec![mid; n], vec![mid; n]], ycc, s: [vec![], vec![], vec![]], scale: 0.0, offset: 0.0 }
    }

    /// Planes that also keep each pixel's phase steps.
    pub fn with_steps(mode: &Mode, scale: f32, offset: f32) -> Planes {
        let n = mode.width * mode.height;
        let mut p = Planes::new(mode);
        p.s = [vec![C::default(); n], vec![C::default(); n], vec![C::default(); n]];
        p.scale = scale;
        p.offset = offset;
        p
    }

    /// Pixel value (not clipped to 0..255) of a sum of phase steps, None if it is empty.
    pub fn value(&self, s: C) -> Option<f32> {
        if s.re == 0.0 && s.im == 0.0 {
            return None;
        }
        Some(crate::level_unclipped(crate::demod::CENTER_HZ + s.arg() * self.scale / (2.0 * std::f32::consts::PI) - self.offset))
    }

    pub fn steps_row_mut(&mut self, chan: Chan, row: usize) -> Option<&mut [C]> {
        let w = self.width;
        let s = &mut self.s[Self::plane(chan)];
        if s.is_empty() {
            None
        } else {
            Some(&mut s[row * w..(row + 1) * w])
        }
    }

    /// How noisy rows `rows` are: the typical pixel-to-pixel scatter that is not picture
    /// (the median of each pixel against the mean of its two neighbours, scaled to a
    /// standard deviation), in pixel levels, averaged over the planes.
    pub fn noise(&self, rows: std::ops::Range<usize>) -> f32 {
        let w = self.width;
        let mut d: Vec<f32> = Vec::new();
        for k in 0..3 {
            for y in rows.clone() {
                let r = &self.p[k][y * w..(y + 1) * w];
                for x in 1..w - 1 {
                    d.push((r[x] - 0.5 * (r[x - 1] + r[x + 1])).abs());
                }
            }
        }
        if d.is_empty() {
            return 0.0;
        }
        let m = d.len() / 2;
        let med = *d.select_nth_unstable_by(m, f32::total_cmp).1;
        // |x - (l + r)/2| of white noise has a deviation of sqrt(1.5) sigma; median/0.6745.
        med / 0.6745 / 1.5f32.sqrt()
    }

    /// Smooth away noise over `rows`, from the phase steps: each pixel's steps are summed
    /// with its neighbours' (which weighs strong signal over noise, as the demodulator
    /// does). Colour is smoothed over `color_r` pixels around, brightness over `luma_r`
    /// (the eye sees detail in brightness, while noise in three separate colour channels
    /// is what turns a weak picture into confetti). Does nothing without the steps.
    pub fn denoise(&mut self, rows: std::ops::Range<usize>, luma_r: usize, color_r: usize) {
        if self.s[0].is_empty() || rows.is_empty() || (luma_r == 0 && color_r == 0) {
            return;
        }
        let (w, y0, y1) = (self.width, rows.start, rows.end.min(self.height));
        let boxed = |s: &[C], r: usize| -> Vec<C> {
            // Box sums, rows then columns (only over the rows given).
            let h = y1 - y0;
            let mut t = vec![C::default(); w * h];
            for y in 0..h {
                let row = &s[(y0 + y) * w..(y0 + y + 1) * w];
                let mut acc = C::default();
                let mut pre = Vec::with_capacity(w + 1);
                pre.push(acc);
                for c in row {
                    acc = acc.add(*c);
                    pre.push(acc);
                }
                for x in 0..w {
                    let (a, b) = (x.saturating_sub(r), (x + r + 1).min(w));
                    t[y * w + x] = C { re: pre[b].re - pre[a].re, im: pre[b].im - pre[a].im };
                }
            }
            let mut o = vec![C::default(); w * h];
            for x in 0..w {
                let mut acc = C::default();
                let mut pre = Vec::with_capacity(h + 1);
                pre.push(acc);
                for y in 0..h {
                    acc = acc.add(t[y * w + x]);
                    pre.push(acc);
                }
                for y in 0..h {
                    let (a, b) = (y.saturating_sub(r), (y + r + 1).min(h));
                    o[y * w + x] = C { re: pre[b].re - pre[a].re, im: pre[b].im - pre[a].im };
                }
            }
            o
        };
        let vals = |p: &Planes, k: usize, r: usize| -> Vec<Option<f32>> { boxed(&p.s[k], r).into_iter().map(|c| p.value(c)).collect() };
        if self.ycc {
            // Brightness and colour are sent apart already.
            for (k, r) in [(0, luma_r), (1, color_r), (2, color_r)] {
                if r == 0 {
                    continue;
                }
                let v = vals(self, k, r);
                for (i, x) in v.into_iter().enumerate() {
                    if let Some(x) = x {
                        self.p[k][y0 * w + i] = x;
                    }
                }
            }
            return;
        }
        // R, G, B: colour from the strongly smoothed channels, brightness from the lightly
        // smoothed ones.
        let heavy: Vec<Vec<Option<f32>>> = (0..3).map(|k| vals(self, k, color_r)).collect();
        let light: Vec<Vec<Option<f32>>> = (0..3).map(|k| vals(self, k, luma_r)).collect();
        let luma = |v: [f32; 3]| 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2];
        let h = y1 - y0;
        let dy: Vec<Option<f32>> = (0..w * h)
            .map(|i| match (heavy[0][i], heavy[1][i], heavy[2][i], light[0][i], light[1][i], light[2][i]) {
                (Some(h0), Some(h1), Some(h2), Some(l0), Some(l1), Some(l2)) => Some(luma([l0, l1, l2]) - luma([h0, h1, h2])),
                _ => None,
            })
            .collect();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let (Some(h0), Some(h1), Some(h2), Some(mut d)) = (heavy[0][i], heavy[1][i], heavy[2][i], dy[i]) else {
                    continue;
                };
                // Where noise swamps a pixel's steps their sum points anywhere, which
                // shows as a lone dot: one far from all its neighbours takes their median.
                let mut nb: Vec<f32> = Vec::with_capacity(9);
                for yy in y.saturating_sub(1)..(y + 2).min(h) {
                    for xx in x.saturating_sub(1)..(x + 2).min(w) {
                        if let Some(v) = dy[yy * w + xx] {
                            nb.push(v);
                        }
                    }
                }
                nb.sort_by(f32::total_cmp);
                let med = nb[nb.len() / 2];
                if (d - med).abs() > OUTLIER {
                    d = med;
                }
                let hv = [h0, h1, h2];
                for k in 0..3 {
                    self.p[k][y0 * w + i] = hv[k] + d;
                }
            }
        }
    }

    pub fn plane(chan: Chan) -> usize {
        match chan {
            Chan::R | Chan::Y | Chan::Y2 => 0,
            Chan::G | Chan::Cr => 1,
            Chan::B | Chan::Cb => 2,
        }
    }

    pub fn row_mut(&mut self, chan: Chan, row: usize) -> &mut [f32] {
        let w = self.width;
        &mut self.p[Self::plane(chan)][row * w..(row + 1) * w]
    }

    /// Compose rows into `rgb`.
    pub fn to_rgb(&self, rows: std::ops::Range<usize>, rgb: &mut [u8]) {
        for y in rows {
            for x in 0..self.width {
                let i = y * self.width + x;
                let (a, b, c) = (self.p[0][i], self.p[1][i], self.p[2][i]);
                let px = if self.ycc { ycc_to_rgb(a, b, c) } else { [a, b, c] };
                for k in 0..3 {
                    rgb[i * 3 + k] = px[k].round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

/// Full-range BT.601 (JPEG) Y, Cr, Cb to R, G, B.
pub fn ycc_to_rgb(y: f32, cr: f32, cb: f32) -> [f32; 3] {
    let (cr, cb) = (cr - 128.0, cb - 128.0);
    [y + 1.402 * cr, y - 0.714136 * cr - 0.344136 * cb, y + 1.772 * cb]
}

pub fn rgb_to_ycc(r: f32, g: f32, b: f32) -> [f32; 3] {
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    [y, 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b, 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b]
}

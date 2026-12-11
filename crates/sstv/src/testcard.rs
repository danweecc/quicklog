//! A test card: colour bars, grey steps, fine vertical and horizontal lines, a ramp.
//! Used to measure decoding and as a default picture to send.

use crate::modes::Mode;
use crate::picture::Picture;

pub fn testcard(mode: &'static Mode) -> Picture {
    let mut p = Picture::new(mode);
    let (w, h) = (p.width, p.height);
    let bars: [[u8; 3]; 8] = [
        [255, 255, 255],
        [255, 255, 0],
        [0, 255, 255],
        [0, 255, 0],
        [255, 0, 255],
        [255, 0, 0],
        [0, 0, 255],
        [0, 0, 0],
    ];
    for y in 0..h {
        for x in 0..w {
            let fy = y as f32 / h as f32;
            let fx = x as f32 / w as f32;
            let px = if fy < 0.35 {
                bars[(fx * 8.0) as usize % 8]
            } else if fy < 0.5 {
                let g = ((fx * 8.0) as u32 * 255 / 7) as u8;
                [g, g, g]
            } else if fy < 0.7 {
                // Vertical lines getting finer to the right: 8, 4, 2 px periods.
                let period = if fx < 0.33 { 8 } else if fx < 0.66 { 4 } else { 2 };
                let v = if (x / (period / 2)) % 2 == 0 { 255 } else { 0 };
                [v, v, v]
            } else if fy < 0.85 {
                let v = if (y / 2) % 2 == 0 { 230 } else { 30 };
                [v, (fx * 255.0) as u8, 255 - v]
            } else {
                let g = (fx * 255.0) as u8;
                [g, 128, 255 - g]
            };
            let i = (y * w + x) * 3;
            p.px[i..i + 3].copy_from_slice(&px);
        }
    }
    p.rows = h;
    p
}

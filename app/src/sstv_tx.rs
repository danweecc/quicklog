//! SSTV sending: the picture library, cropping a picture to the mode, and the callsign and
//! text overlay.

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::RgbImage;
use sstv::{Mode, Picture};
use std::path::{Path, PathBuf};

/// Pictures to send: the data folder's sstv/library folder.
pub fn library() -> PathBuf {
    crate::sstv::folder().join("library")
}

pub fn list() -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(library()) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp")))
        .collect();
    v.sort();
    v
}

/// Copy pictures into the library (keeps the name; adds a number if it's taken).
pub fn add(files: &[PathBuf]) -> std::io::Result<()> {
    let dir = library();
    std::fs::create_dir_all(&dir)?;
    for f in files {
        let Some(name) = f.file_name() else { continue };
        let mut to = dir.join(name);
        let mut n = 2;
        while to.exists() {
            let stem = f.file_stem().unwrap_or_default().to_string_lossy();
            let ext = f.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            to = dir.join(format!("{stem}-{n}{ext}"));
            n += 1;
        }
        std::fs::copy(f, to)?;
    }
    Ok(())
}

pub fn load(path: &Path) -> Option<RgbImage> {
    image::open(path).ok().map(|i| i.to_rgb8())
}

/// Scale to cover the mode's frame and crop the middle.
pub fn fit(src: &RgbImage, w: u32, h: u32) -> RgbImage {
    let (sw, sh) = (src.width().max(1) as f32, src.height().max(1) as f32);
    let s = (w as f32 / sw).max(h as f32 / sh);
    let (cw, ch) = (((w as f32 / s).round() as u32).clamp(1, src.width()), ((h as f32 / s).round() as u32).clamp(1, src.height()));
    let (x, y) = ((src.width() - cw) / 2, (src.height() - ch) / 2);
    let crop = image::imageops::crop_imm(src, x, y, cw, ch).to_image();
    image::imageops::resize(&crop, w, h, image::imageops::FilterType::Triangle)
}

fn font() -> Option<&'static FontArc> {
    static FONT: std::sync::OnceLock<Option<FontArc>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        let candidates: &[&str] = if cfg!(target_os = "macos") {
            &["/System/Library/Fonts/Supplemental/Arial Bold.ttf", "/System/Library/Fonts/Supplemental/Arial Black.ttf"]
        } else if cfg!(windows) {
            &[r"C:\Windows\Fonts\arialbd.ttf", r"C:\Windows\Fonts\ARIALBD.TTF", r"C:\Windows\Fonts\segoeuib.ttf"]
        } else {
            &[
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf",
                "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
            ]
        };
        candidates.iter().find_map(|p| std::fs::read(p).ok().and_then(|b| FontArc::try_from_vec(b).ok()))
    })
    .as_ref()
}

/// Coverage mask of one line of text, `px` high, and its width.
fn mask(text: &str, px: f32) -> Option<(Vec<f32>, usize, usize)> {
    let f = font()?;
    let sf = f.as_scaled(PxScale::from(px));
    let mut x = 0.0f32;
    let mut glyphs = Vec::new();
    let mut prev = None;
    for c in text.chars() {
        let id = f.glyph_id(c);
        if let Some(p) = prev {
            x += sf.kern(p, id);
        }
        glyphs.push(id.with_scale_and_position(PxScale::from(px), ab_glyph::point(x, sf.ascent())));
        x += sf.h_advance(id);
        prev = Some(id);
    }
    let (w, h) = (x.ceil() as usize + 2, (sf.ascent() - sf.descent()).ceil() as usize + 2);
    let mut m = vec![0.0f32; w * h];
    for g in glyphs {
        if let Some(o) = f.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, c| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    let i = py as usize * w + px as usize;
                    m[i] = m[i].max(c);
                }
            });
        }
    }
    Some((m, w, h))
}

/// Draw one line of text with a dark outline at (x, y) (top-left), shrinking it to fit
/// `max_w`. Returns the height used.
fn draw_text(img: &mut RgbImage, text: &str, x: i32, y: i32, px: f32, max_w: f32, colour: [u8; 3]) -> f32 {
    if text.trim().is_empty() {
        return 0.0;
    }
    let Some((_, w0, _)) = mask(text, px) else { return 0.0 };
    let px = if w0 as f32 > max_w { px * max_w / w0 as f32 } else { px };
    let Some((m, w, h)) = mask(text, px) else { return 0.0 };
    let r = (px / 14.0).ceil().max(1.0) as i32;
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let at = |mx: i32, my: i32| -> f32 { if mx < 0 || my < 0 || mx >= w as i32 || my >= h as i32 { 0.0 } else { m[my as usize * w + mx as usize] } };
    for my in -r..h as i32 + r {
        for mx in -r..w as i32 + r {
            let (ix, iy) = (x + mx, y + my);
            if ix < 0 || iy < 0 || ix >= iw || iy >= ih {
                continue;
            }
            // Outline: the text grown by r.
            let mut o = 0.0f32;
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx * dx + dy * dy <= r * r {
                        o = o.max(at(mx + dx, my + dy));
                    }
                }
            }
            let c = at(mx, my);
            if o <= 0.0 {
                continue;
            }
            let p = img.get_pixel_mut(ix as u32, iy as u32);
            for k in 0..3 {
                let dark = p[k] as f32 * (1.0 - o * 0.85);
                p[k] = (dark * (1.0 - c) + colour[k] as f32 * c).round() as u8;
            }
        }
    }
    h as f32
}

/// The picture to send: `src` cropped to the mode, the callsign large at the top left,
/// the text lines at the bottom.
pub fn compose(src: &RgbImage, mode: &'static Mode, callsign: &str, text: &str) -> Picture {
    let (w, h) = (mode.width as u32, mode.height as u32);
    let mut img = fit(src, w, h);
    let margin = (w as f32 * 0.025).round();
    if !callsign.trim().is_empty() {
        draw_text(&mut img, callsign.trim(), margin as i32, (margin * 0.6) as i32, h as f32 * 0.17, w as f32 - 2.0 * margin, [255, 225, 0]);
    }
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let px = h as f32 * 0.10;
    let mut y = h as f32 - margin * 0.6;
    for l in lines.iter().rev() {
        y -= px * 1.15;
        draw_text(&mut img, l, margin as i32, y as i32, px, w as f32 - 2.0 * margin, [255, 255, 255]);
    }
    let mut p = Picture::new(mode);
    p.px.copy_from_slice(img.as_raw());
    p.rows = p.height;
    p
}

/// Audio of the whole transmission (VIS header and picture) at 48 kHz.
pub const TX_RATE: u32 = 48000;
pub fn audio(p: &Picture) -> Vec<f32> {
    let opt = sstv::encode::Options { lead_s: 0.2, ..Default::default() };
    let mut a: Vec<f32> = sstv::encode::encode(p, TX_RATE, &opt).into_iter().map(|s| s * 0.5).collect();
    a.extend(std::iter::repeat_n(0.0, TX_RATE as usize / 4));
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A composed picture decodes, and the overlay is there (callsign pixels are yellow).
    #[test]
    fn compose_and_decode() {
        let mode = sstv::modes::by_name("M1").unwrap();
        let src = RgbImage::from_fn(640, 360, |x, y| image::Rgb([(x / 3) as u8, (y / 2) as u8, 90]));
        let p = compose(&src, mode, "9V1ZV", "UR 595 TNX");
        assert_eq!((p.width, p.height), (320, 256));
        if font().is_some() {
            let yellow = (0..60).flat_map(|y| (0..200).map(move |x| (x, y))).filter(|&(x, y)| {
                let c = p.pixel(x, y);
                c[0] > 230 && c[1] > 200 && c[2] < 40
            });
            assert!(yellow.count() > 300, "callsign drawn");
        }
        let a = audio(&p);
        let mut d = sstv::Decoder::new(TX_RATE);
        let mut got = None;
        for c in a.chunks(4096) {
            for e in d.feed(c) {
                if let sstv::Event::Finished(q) = e {
                    got = Some(q);
                }
            }
        }
        let q = got.expect("decoded");
        if let Ok(dir) = std::env::var("SSTV_PNG") {
            image::RgbImage::from_raw(320, 256, p.px.clone()).unwrap().save(format!("{dir}/tx_sent.png")).unwrap();
            image::RgbImage::from_raw(320, 256, q.px.clone()).unwrap().save(format!("{dir}/tx_decoded.png")).unwrap();
        }
        assert_eq!(q.mode.vis, mode.vis);
    }
}

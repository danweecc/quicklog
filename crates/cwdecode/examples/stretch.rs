//! A recording's stretches decoded against what a listener heard there: letter and element
//! error rates. The decoder runs from the start of the file; the text it gives while each
//! stretch plays (plus a second after, for the gap that ends the last letter) is matched to
//! the best place for the reference.
//!
//! stretch <file.iq> <rate> <offset Hz> <from s> <to s> <reference> [<from> <to> <ref>]...
use cwdecode::decoder::Decoder;
use cwdecode::dsp::C32;
use cwdecode::spectrum::Spectrum;

/// Dits and dahs, letters parted by `|`, words by `/`.
fn elements(text: &str) -> String {
    let mut out = String::new();
    for (i, w) in text.split_whitespace().enumerate() {
        if i > 0 {
            out.push('/');
        }
        for (j, c) in w.chars().enumerate() {
            if j > 0 {
                out.push('|');
            }
            out.push_str(cwdecode::morse::pattern_of(c).unwrap_or("?"));
        }
    }
    out
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rate: u32 = a[2].parse().unwrap();
    let off: f32 = a[3].parse().unwrap();
    let b = std::fs::read(&a[1]).unwrap();
    let iq: Vec<C32> = b.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    let mut sp = Spectrum::new(16384 * rate as usize / 48000, rate);
    sp.push(&iq, 0.0);
    let peak = sp.peak_near(off, 40.0);
    let mut d = Decoder::new(rate, peak as f64, cwdecode::soft::Params::default());
    let mut at = 0usize;
    let (mut le, mut ln, mut ee, mut en) = (0, 0, 0, 0);
    for s in a[4..].chunks(3) {
        let (from, to): (f32, f32) = (s[0].parse().unwrap(), s[1].parse().unwrap());
        let want = s[2].to_lowercase();
        let i0 = ((from * rate as f32) as usize).min(iq.len());
        let i1 = (((to + 1.0) * rate as f32) as usize).min(iq.len());
        let i0 = i0.max(at);
        d.process(&iq[at..i0]);
        let before = d.raw_text().chars().count();
        d.process(&iq[i0..i1]);
        at = i1;
        let got: String = d.raw_text().chars().skip(before.saturating_sub(2)).collect();
        let got = cwdecode::score::normalize(&got);
        let l = cwdecode::score::best_match_distance(&want, &got);
        let e = cwdecode::score::best_match_distance(&elements(&want), &elements(&got));
        let n = want.chars().count();
        let m = elements(&want).len();
        println!("{from:>6.1}-{to:<6.1} want {want:<14} got {got:<24} letters {l}/{n}  elements {e}/{m}");
        (le, ln, ee, en) = (le + l, ln + n, ee + e, en + m);
    }
    println!("ALL letters {:.3} ({le}/{ln})  elements {:.3} ({ee}/{en})", le as f32 / ln as f32, ee as f32 / en as f32);
}

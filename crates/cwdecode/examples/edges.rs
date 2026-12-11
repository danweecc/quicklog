//! Key-down/key-up run lengths (ms) at the start of each over in a recording, from a
//! simple threshold on a narrow Gaussian filter. For looking at how real senders start.
//!
//! edges <file.iq> <rate> <offset Hz> [runs per over]
use cwdecode::dsp::C32;
use cwdecode::frontend::Channel;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let b = std::fs::read(&a[1]).unwrap();
    let rate: u32 = a[2].parse().unwrap();
    let off: f64 = a[3].parse().unwrap();
    let n: usize = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(24);
    let iq: Vec<C32> = b.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    let mut ch = Channel::new(rate, off, 1);
    ch.set_gaussian(8.0);
    let mut amp = Vec::new();
    ch.process(&iq, |x| amp.push(x));
    let mut s = amp.clone();
    s.sort_by(|a, b| a.total_cmp(b));
    let lo = s[s.len() / 5];
    let hi = s[s.len() * 97 / 100];
    let th = (lo * hi).sqrt();
    println!("ticks {} (2 ms), noise {lo:.4} peak {hi:.4} threshold {th:.4}", amp.len());
    // Runs.
    let mut runs: Vec<(bool, usize, usize)> = Vec::new(); // (down, start tick, len)
    let mut d = false;
    for (i, &x) in amp.iter().enumerate() {
        // Hysteresis, so noise near the threshold does not chop runs up.
        d = if d { x > th / 1.5 } else { x > th * 1.5 };
        match runs.last_mut() {
            Some(r) if r.0 == d => r.2 += 1,
            _ => runs.push((d, i, 1)),
        }
    }
    for (k, r) in runs.iter().enumerate() {
        if !r.0 && r.2 * 2 >= 400 && k + 1 < runs.len() {
            let t = runs[k + 1].1 as f32 * 0.002;
            let mut line = format!("{t:7.2}s after {:4} ms up:", r.2 * 2);
            for q in runs.iter().skip(k + 1).take(n) {
                line.push_str(&format!(" {}{}", if q.0 { '+' } else { '-' }, q.2 * 2));
            }
            println!("{line}");
        }
    }
}

//! VIS detector: what true headers score at each SNR, and the best that picture content
//! and noise without a header score. `visbench`
use sstv::demod::Demod;
use sstv::encode::{encode, Options};
use sstv::vis::VisDetector;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f32 {
        let (u, v) = (self.next().max(1e-12), self.next());
        ((-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
    }
}

fn run(x: &[f32], rate: u32, lo: bool) -> Vec<sstv::vis::Vis> {
    let mut d = Demod::new(rate);
    d.z_out = Some(Vec::new());
    let mut v = VisDetector::new(d.rate, d.scale());
    if lo {
        v.min_leader = 0.0;
        v.min_bits = 0.0;
    }
    let mut out = Vec::new();
    for c in x.chunks(2048) {
        let mut s = Vec::new();
        d.feed(c, &mut s);
        let z = std::mem::take(d.z_out.as_mut().unwrap());
        if let Some(h) = v.feed(&s, &z) {
            out.push(h);
        }
    }
    out
}

fn noisy(x: &[f32], rate: u32, snr: f32, seed: u64) -> Vec<f32> {
    let sigma = (0.5 / 10f64.powf(snr as f64 / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt() as f32;
    let mut r = Rng(seed | 1);
    x.iter().map(|&v| v + sigma * r.gauss()).collect()
}

fn main() {
    let rate = 12000;
    // True headers: 20 trials per SNR with different noise, modes and mistuning.
    println!("true headers (found / right code / mean leader, bits)");
    for snr in [0.0f32, -4.0, -6.0, -8.0, -10.0, -12.0] {
        let (mut found, mut right, mut sl, mut sb) = (0, 0, 0.0, 0.0);
        for t in 0..20u64 {
            let m = &sstv::MODES[t as usize % sstv::MODES.len()];
            let card = sstv::testcard::testcard(m);
            let mut a = vec![0.0f32; rate as usize];
            let mut e = encode(&card, rate, &Options { offset_hz: (t as f32 * 37.0) % 200.0 - 100.0, clock_ppm: 0.0, lead_s: 0.0 });
            e.truncate((0.91 + 3.0) as usize * rate as usize);
            a.extend(e);
            let x = noisy(&a, rate, snr, t * 7919 + 1);
            let hs = run(&x, rate, false);
            if std::env::var("VB_DEBUG").is_ok() {
                eprintln!("{snr} {} want {}: {:?}", t, m.vis, hs.iter().map(|h| (h.code, h.end_ms, (h.leader * 100.0).round(), (h.bits * 100.0).round())).collect::<Vec<_>>());
            }
            if let Some(h) = hs.iter().find(|h| (h.end_ms as f64 - 1910.0).abs() < 30.0) {
                found += 1;
                right += (h.code == m.vis) as i32;
                sl += h.leader;
                sb += h.bits;
            }
        }
        println!("{snr:5.0} dB  {found:2}/20  {right:2}/20  {:.2} {:.2}", sl / found.max(1) as f32, sb / found.max(1) as f32);
    }
    // No header: picture content (the header cut off) in noise, and noise alone.
    println!("no header: candidates with no thresholds, best (leader, bits)");
    for snr in [20.0f32, 6.0, 0.0, -6.0] {
        let mut all = Vec::new();
        for m in sstv::MODES.iter().take(8) {
            let card = sstv::testcard::testcard(m);
            let e = encode(&card, rate, &Options::default());
            let x = noisy(&e[(1.0 * rate as f64) as usize..], rate, snr, m.vis as u64);
            all.extend(run(&x, rate, true));
        }
        all.sort_by(|a, b| b.score.total_cmp(&a.score));
        let top: Vec<String> = all.iter().take(5).map(|h| format!("({:.2},{:.2})", h.leader, h.bits)).collect();
        println!("pictures {snr:5.0} dB: {} candidates; best {}", all.len(), top.join(" "));
    }
    let mut r = Rng(99);
    let x: Vec<f32> = (0..rate * 1200).map(|_| r.gauss()).collect();
    let mut all = run(&x, rate, true);
    all.sort_by(|a, b| b.score.total_cmp(&a.score));
    let top: Vec<String> = all.iter().take(5).map(|h| format!("({:.2},{:.2})", h.leader, h.bits)).collect();
    println!("noise 20 min: {} candidates; best {}", all.len(), top.join(" "));
}

//! How much text the decoder shows where nobody is sending: white noise, and the empty
//! spots of real recordings. Letters per minute; less is better.
//!
//! cargo run --release -p cwdecode --features tune --example noise -- [file.iq rate]...
use cwdecode::decoder::Decoder;
use cwdecode::dsp::C32;
use cwdecode::gen::{self, Signal};
use cwdecode::spectrum::Spectrum;

fn letters(d: &Decoder) -> (usize, String) {
    let t = d.text();
    (t.chars().filter(|c| *c != ' ').count(), t)
}

/// One line per burst (between pauses): the confidence of each of its letters.
fn dump(tag: &str, d: &Decoder) {
    if std::env::var("DUMP").is_err() {
        return;
    }
    for b in d.soft.chars(usize::MAX).split(|c| c.pause) {
        let q: Vec<String> = b.iter().filter(|c| c.ch != ' ').map(|c| format!("{}{:.2}/{:.1}", c.ch, c.q, c.contrast)).collect();
        if !q.is_empty() {
            println!("DUMP {tag} {}", q.join(" "));
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("weak") {
        // Weak signals with pauses, to see how their letters' confidence compares.
        for snr in [6.0, 4.0, 2.0, 0.0] {
            for seed in 1..=4u64 {
                let wpm = [16.0, 20.0, 24.0, 30.0][seed as usize - 1];
                let mut sigs = Vec::new();
                let mut t = 1.0;
                for text in ["CQ CQ DE YB1JCD K", "YB1JCD DE G0ABC 599 TU", "R UR 5NN BK", "TU EE", "QRZ?"] {
                    let mut s = Signal::new(text, wpm, 300.0);
                    s.start_s = t;
                    s.fist.jitter = 0.05;
                    let (_, end) = gen::keying(&s.text, &s.fist, t, &mut gen::Rng::new(seed));
                    t = end + 4.0;
                    sigs.push(s);
                }
                let iq = gen::render(&sigs, 12000, snr, seed + 50);
                let mut d = Decoder::new(12000, 300.0, Default::default());
                d.process(&iq);
                dump(&format!("weak{snr}"), &d);
                println!("{snr} dB {wpm} wpm: {}", d.text());
            }
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("crowd") {
        // The wanted station with others every 120 Hz on both sides, all keying at once.
        for wpm in [18.0, 25.0, 32.0] {
            let mut sigs = Vec::new();
            for k in -4i32..=4 {
                let text = if k == 0 { "CQ TEST DE G0ABC G0ABC TEST CQ TEST DE G0ABC" } else { "CQ CQ TEST DE YB1JCD YB1JCD YB1JCD CQ CQ TEST YB1JCD" };
                let mut s = Signal::new(text, wpm + 1.7 * k as f64, 300.0 + 120.0 * k as f64);
                s.start_s = if k == 0 { 2.0 } else { 0.3 * k.abs() as f64 };
                sigs.push(s);
            }
            let iq = gen::render(&sigs, 12000, 12.0, 3);
            let mut d = Decoder::new(12000, 300.0, Default::default());
            d.process(&iq);
            dump("crowd", &d);
            println!("crowd {wpm} wpm: {}", d.text());
        }
        return;
    }
    let verbose = std::env::var("VERBOSE").is_ok();
    let (mut n, mut min) = (0, 0.0);
    for seed in 1..=8u64 {
        let mut s = Signal::new(&"cq test ".repeat(40), 20.0, 900.0);
        s.amp = 0.0;
        let iq = gen::render(&[s], 12000, 0.0, seed);
        let mut d = Decoder::new(12000, 300.0, Default::default());
        d.process(&iq);
        dump("white", &d);
        let (k, t) = letters(&d);
        n += k;
        min += iq.len() as f64 / 12000.0 / 60.0;
        if verbose {
            println!("  white {seed}: {t}");
        }
    }
    println!("white noise: {:.1} letters/min over {min:.1} min", n as f64 / min);
    let a: Vec<String> = std::env::args().skip(1).collect();
    for f in a.chunks(2) {
        let rate: u32 = f[1].parse().unwrap();
        let b = std::fs::read(&f[0]).unwrap();
        let b = &b[..b.len().min(rate as usize * 8 * 100)]; // 100 s is plenty
        let iq: Vec<C32> = b.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
        // Short frames, keeping the highest, so a briefly keyed signal shows too.
        let mut sp = Spectrum::new((rate / 12).next_power_of_two() as usize, rate);
        let mut top = vec![0f32; sp.size];
        let mut avg = vec![0f32; sp.size];
        let mut frames = 0;
        for c in iq.chunks(sp.size) {
            sp.push(c, 1.0);
            frames += 1;
            for k in 0..sp.size {
                top[k] = top[k].max(sp.power[k]);
                avg[k] += sp.power[k];
            }
        }
        let med = |v: &[f32]| {
            let mut v = v.to_vec();
            v.sort_unstable_by(|a, b| a.total_cmp(b));
            v[v.len() / 2]
        };
        let (mt, ma) = (med(&top), med(&avg));
        let w = (120.0 / sp.bin_hz()) as usize;
        let edge = sp.size / 10;
        let mut spots = Vec::new();
        let mut k = edge + w;
        while k < sp.size - edge - w {
            // Quiet for 120 Hz each way: no bin ever far above, or on average above, the rest.
            if (k - w..=k + w).all(|j| top[j] < 3.0 * mt && avg[j] < 1.6 * ma) {
                spots.push(sp.freq_of(k) as f64);
                k += 2 * w;
            } else {
                k += w / 4;
            }
        }
        let step = (spots.len() / 10).max(1);
        let (mut n, mut min) = (0, 0.0);
        for f in spots.iter().step_by(step) {
            let mut d = Decoder::new(rate, *f, Default::default());
            d.process(&iq);
            dump("empty", &d);
            let (k, t) = letters(&d);
            n += k;
            min += iq.len() as f64 / rate as f64 / 60.0;
            if verbose {
                println!("  {f:.0}: {t}");
            }
        }
        println!("{}: {:.1} letters/min at {} empty spots ({} found, {frames} frames)", f[0], n as f64 / min.max(1e-9), spots.iter().step_by(step).count(), spots.len());
    }
}

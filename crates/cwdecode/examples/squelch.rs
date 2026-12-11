//! Dump decoded characters with confidence, on noise and on real recordings, to tune the squelch.
use cwdecode::decoder::Decoder;
use cwdecode::dsp::C32;
use cwdecode::gen::{self, Signal};

fn dump(tag: &str, d: &Decoder) {
    let v = d.soft.chars(100000);
    let mut s = String::new();
    for c in v {
        if c.ch == ' ' {
            s.push_str(if c.pause { " || " } else { " " });
        } else {
            s.push_str(&format!("{}[{:.1}/{:.0}]", c.ch, c.q, c.snr));
        }
    }
    println!("{tag}: {s}");
}

fn read(f: &str) -> Vec<C32> {
    let b = std::fs::read(f).unwrap();
    b.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect()
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or("noise".into());
    if mode == "noise" {
        for seed in 1..4 {
            let mut s = Signal::new("cq cq cq de test test test k cq cq cq de test test k cq cq cq de test test test k", 20.0, 900.0);
            s.amp = 0.0;
            let iq = gen::render(&[s], 12000, 0.0, seed);
            let mut d = Decoder::new(12000, 300.0, Default::default());
            d.process(&iq);
            dump(&format!("noise{seed} {:.0}s", iq.len() as f32 / 12000.0), &d);
        }
    } else if mode == "calls" {
        // wpm snr: the same CQ repeated with pauses between, like a station calling.
        let w: f64 = std::env::args().nth(2).unwrap().parse().unwrap();
        let snr: f64 = std::env::args().nth(3).unwrap().parse().unwrap();
        let gap: f64 = std::env::args().nth(4).and_then(|v| v.parse().ok()).unwrap_or(2.0);
        for seed in 1..=3u64 {
            let mut sigs = Vec::new();
            let mut t = 1.0;
            for _ in 0..5 {
                let mut s = Signal::new("CQ CQ DX DE YB1JCD YB1JCD CQ DX", w, 300.0);
                s.start_s = t;
                s.fist.jitter = 0.05;
                let mut r = gen::Rng::new(seed);
                let (_, end) = gen::keying(&s.text, &s.fist, t, &mut r);
                t = end + gap;
                sigs.push(s);
            }
            let iq = gen::render(&sigs, 12000, snr, seed);
            let mut d = Decoder::new(12000, 300.0, Default::default());
            d.process(&iq);
            if std::env::var("DUMP").is_ok() {
                dump(&format!("{w} wpm seed {seed}"), &d);
            } else {
                println!("{w} wpm seed {seed}: {}", d.text().to_uppercase());
            }
        }
    } else if mode == "trace" {
        // seed t0 t1: the calls signal (30 wpm, 8 dB, 8 s gaps), traced tick by tick.
        let seed: u64 = std::env::args().nth(2).unwrap().parse().unwrap();
        let t0: f64 = std::env::args().nth(3).unwrap().parse().unwrap();
        let t1: f64 = std::env::args().nth(4).unwrap().parse().unwrap();
        let mut sigs = Vec::new();
        let mut t = 1.0;
        for _ in 0..5 {
            let mut s = Signal::new("CQ CQ DX DE YB1JCD YB1JCD CQ DX", 30.0, 300.0);
            s.start_s = t;
            s.fist.jitter = 0.05;
            let mut r = gen::Rng::new(seed);
            let (k, end) = gen::keying(&s.text, &s.fist, t, &mut r);
            if t >= t0 - 10.0 && t <= t1 {
                println!("over at {t:.3}: first keys {:?}", &k[..4.min(k.len())]);
            }
            t = end + 8.0;
            sigs.push(s);
        }
        let iq = gen::render(&sigs, 12000, 8.0, seed);
        let mut d = Decoder::new(12000, 300.0, Default::default());
        let mut line = String::new();
        for (i, c) in iq.chunks(24).enumerate() {
            d.process(c);
            let tt = i as f64 * 0.002;
            if tt >= t0 && tt <= t1 {
                let (sg, mk, a, down) = d.trace();
                line.push_str(&format!("{:.3} a/σ {:5.1} mark/σ {:5.1} {} {:.0}wpm\n", tt, a / sg, mk / sg, if down { "#" } else { "." }, d.wpm()));
            }
        }
        print!("{line}");
        println!("{}", d.text());
    } else if mode == "pair" {
        // wpm1 wpm2 snr: two stations on one frequency, one after the other.
        let a: f64 = std::env::args().nth(2).unwrap().parse().unwrap();
        let b: f64 = std::env::args().nth(3).unwrap().parse().unwrap();
        let snr: f64 = std::env::args().nth(4).unwrap().parse().unwrap();
        for seed in 1..=3u64 {
            let s1 = Signal::new("CQ DX DE EX6X EX6X K", a, 300.0);
            let t1 = 1.0 + 60.0 * 1.2 / a * 1.1 * 1.0 * (s1.text.len() as f64 / 1.0) / 6.0;
            let mut s2 = Signal::new("EX6X DE VU2RBI VU2RBI K", b, 300.0);
            s2.start_s = t1 + 2.0;
            let iq = gen::render(&[s1, s2], 12000, snr, seed);
            let mut d = Decoder::new(12000, 300.0, Default::default());
            d.process(&iq);
            println!("{a}->{b} wpm seed {seed}: {}", d.text().to_uppercase());
        }
    } else if mode == "text" {
        // text wpm snr_db [seeds]
        let text = std::env::args().nth(2).unwrap();
        let wpm: f64 = std::env::args().nth(3).unwrap().parse().unwrap();
        let snr: f64 = std::env::args().nth(4).unwrap().parse().unwrap();
        for seed in 1..=std::env::args().nth(5).and_then(|v| v.parse().ok()).unwrap_or(3u64) {
            let s = Signal::new(&text, wpm, 300.0);
            let iq = gen::render(&[s], 12000, snr, seed);
            let mut d = Decoder::new(12000, 300.0, Default::default());
            d.process(&iq);
            println!("{wpm} wpm {snr} dB seed {seed}: {}   ({:.0} wpm)", d.text().to_uppercase(), d.wpm());
        }
    } else {
        // file rate freq
        let f = std::env::args().nth(2).unwrap();
        let rate: u32 = std::env::args().nth(3).unwrap().parse().unwrap();
        let freq: f64 = std::env::args().nth(4).unwrap().parse().unwrap();
        let iq = read(&f);
        let mut d = Decoder::new(rate, freq, Default::default());
        d.process(&iq);
        dump(&format!("{freq}"), &d);
    }
}

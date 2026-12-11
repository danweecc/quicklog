//! One QSB case traced second by second: the true keying against the best hypothesis' key
//! state, the fade, the mark level against the true one, the speed and the filter.
//!
//! qsbtrace [fade dB] [period s] [SNR dB] [wpm] [seconds] (ORACLE=1: tell the levels the
//! true mark level)
use cwdecode::decoder::Decoder;
use cwdecode::gen::{self, Rng, Signal};

fn main() {
    let a: Vec<f64> = std::env::args().skip(1).filter_map(|v| v.parse().ok()).collect();
    let (db, per, snr, wpm, secs) = (a.first().copied().unwrap_or(15.0), a.get(1).copied().unwrap_or(1.0), a.get(2).copied().unwrap_or(10.0), a.get(3).copied().unwrap_or(24.0), a.get(4).copied().unwrap_or(12.0));
    let text = "cq test w1aw w1aw | cq test ok1rr ok1rr | test yb1jcd ea5jlj 5nn tu";
    let mut s = Signal::new(text, wpm, 300.0);
    s.fist.jitter = 0.08;
    s.fist.drift = 0.05;
    s.fist.pause_s = 2.0;
    s.fade_db = db;
    s.fade_period_s = per;
    let seed = 11;
    let (keys, _) = gen::keying(&s.text, &s.fist, s.start_s, &mut Rng::new(seed));
    let gain = move |t: f64| 10f64.powf(-db / 20.0 * (0.5 - 0.5 * (2.0 * std::f64::consts::PI * t / per).cos()));
    let rate = 8000;
    let iq = gen::render(&[s], rate, snr, seed);
    let mut d = Decoder::new(rate, 300.0, Default::default());
    if std::env::var("ORACLE").is_ok() {
        d.oracle = Some(Box::new(move |t| gain((t - 0.01).max(0.0)) as f32));
    }
    let step = rate as usize / 100; // 10 ms
    let mut row = (String::new(), String::new(), Vec::new());
    let mut text_len = 0;
    for (k, chunk) in iq.chunks(step).enumerate() {
        d.process(chunk);
        let t = (k + 1) as f64 * 0.01;
        if t > secs {
            break;
        }
        let truth = keys.iter().any(|&(a, b)| t - 0.015 >= a && t - 0.015 < b);
        row.0.push(if truth { '#' } else { '.' });
        let (sigma, mark, _out, key) = d.trace();
        row.1.push(if key { '#' } else { '.' });
        row.2.push((gain(t), sigma, mark));
        if row.0.len() == 100 {
            let raw = d.raw_text();
            let new: String = raw.chars().skip(text_len).collect();
            text_len = raw.chars().count();
            let (g0, s0, m0) = row.2[std::env::var("AT").ok().and_then(|v| v.parse().ok()).unwrap_or(50)];
            let lv: String = row.2.iter().map(|&(_, s, m)| { let v = (20.0 * (m / s).log10() / 3.0).round(); if v < 0.0 { '-' } else { char::from_digit(v.min(9.0) as u32, 10).unwrap() } }).collect();
            println!("{:>5.1}s true {}\n       best {}\n       A/σ  {lv}\n       fade {:>5.1} dB  mark/σ {:>5.1} dB  true A/σ {:>5.1} dB  {:>4.1} wpm  filter {:>2.0} ms  text +{new:?}", t - 1.0, row.0, row.1, 20.0 * g0.log10(), 20.0 * (m0 / s0).log10(), 20.0 * (g0 as f32 / s0).log10(), d.wpm(), d.filter_ms());
            row = (String::new(), String::new(), Vec::new());
        }
    }
    println!("text: {}", d.raw_text());
}

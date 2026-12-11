//! A recorded signal traced tick by tick: envelope, evidence, key state, levels.
//!
//! realtrace <file.iq> <rate> <offset Hz> <from s> <to s>
use cwdecode::decoder::Decoder;
use cwdecode::dsp::C32;
use cwdecode::spectrum::Spectrum;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rate: u32 = a[2].parse().unwrap();
    let off: f32 = a[3].parse().unwrap();
    let (from, to): (f64, f64) = (a[4].parse().unwrap(), a[5].parse().unwrap());
    let b = std::fs::read(&a[1]).unwrap();
    let iq: Vec<C32> = b.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    let mut sp = Spectrum::new(16384 * rate as usize / 48000, rate);
    sp.push(&iq, 0.0);
    let peak = sp.peak_near(off, 40.0);
    let mut d = Decoder::new(rate, peak as f64, Default::default());
    let step = rate as usize / 500; // one tick
    let mut rows = (String::new(), String::new(), String::new(), String::new());
    let digit = |v: f32| -> char { let v = (v / 3.0).round(); if v < 0.0 { '-' } else { char::from_digit(v.min(9.0) as u32, 10).unwrap() } };
    let mut shown = 0;
    for (k, chunk) in iq.chunks(step).enumerate() {
        d.process(chunk);
        let t = (k + 1) as f64 * 0.002;
        if t < from {
            shown = d.raw_text().chars().count();
            continue;
        }
        if t > to {
            break;
        }
        if k % 2 == 0 {
            continue; // every other tick, 4 ms a column
        }
        let (s, m, f, env, llr) = d.trace_levels();
        rows.0.push(digit(20.0 * (env / s).log10()));
        rows.1.push(if llr > 2.0 { '+' } else if llr < -2.0 { '-' } else { '0' });
        rows.2.push(if d.trace().3 { '#' } else { '.' });
        rows.3.push(digit(20.0 * (if f > 0.0 { f } else { m } / s).log10()));
        if rows.0.len() == 125 {
            let raw = d.raw_text();
            let new: String = raw.chars().skip(shown).collect();
            shown = raw.chars().count();
            println!("{:>6.1}s env  {}\n        llr  {}\n        key  {}\n        ftA  {}   plain A/σ {:.1} dB  {:.0} wpm {:.0} ms  +{new:?}", t - 0.5, rows.0, rows.1, rows.2, rows.3, 20.0 * (m / s).log10(), d.wpm(), d.filter_ms());
            rows = (String::new(), String::new(), String::new(), String::new());
        }
    }
}

//! Language-model bench: the soft decoder with and without the QSO language model, on the
//! real recordings (all signals in parallel) and on weak synthetic overs.
//!
//! cargo run --release -p cwdecode --features tune --example lmbench -- [real|synth|all] [dir]
//! LM=<weight> etc. as for `soft::Params` (read from the environment with `tune`).
use cwdecode::dsp::C32;
use cwdecode::gen::{self, Rng, Signal};
use cwdecode::score;
use cwdecode::soft::Params;
use cwdecode::spectrum::Spectrum;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn decode(iq: &[C32], rate: u32, freq: f64, p: &Params) -> String {
    let mut d = cwdecode::decoder::Decoder::new(rate, freq, p.clone());
    d.process(iq);
    d.text()
}

fn par<J: Sync, R: Send + Default + Clone>(jobs: &[J], f: impl Fn(&J) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(vec![R::default(); jobs.len()]);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let j = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(j) else { break };
                let r = f(job);
                out.lock().unwrap()[j] = r;
            });
        }
    });
    out.into_inner().unwrap()
}

fn real(dir: &str, p: &Params) {
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    // (iq file, rate, offset, overs)
    let mut jobs = Vec::new();
    for f in files.iter().filter(|f| f.extension().map(|e| e == "iq").unwrap_or(false)) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let rate: u32 = if name.contains("_48k") { 48000 } else if name.contains("_12k") { 12000 } else { continue };
        for t in &files {
            let n = t.file_name().unwrap().to_string_lossy().to_string();
            if !(n.starts_with(&format!("{name}_")) && n.ends_with(".txt")) {
                continue;
            }
            let text = std::fs::read_to_string(t).unwrap();
            let overs: Vec<String> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).map(score::normalize).collect();
            let Some(off) = n.trim_end_matches(".txt").rsplit('_').next().and_then(|x| x.parse::<f64>().ok()) else { continue };
            if !overs.is_empty() {
                jobs.push((f.clone(), rate, off, overs));
            }
        }
    }
    let t0 = std::time::Instant::now();
    let res = par(&jobs, |(f, rate, off, overs)| {
        let bytes = std::fs::read(f).unwrap();
        let iq: Vec<C32> = bytes.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
        let mut sp = Spectrum::new(if *rate == 48000 { 16384 } else { 4096 }, *rate);
        sp.push(&iq, 0.0);
        let freq = sp.peak_near(*off as f32, 40.0) as f64;
        let t = std::time::Instant::now();
        let s = decode(&iq, *rate, freq, p);
        let (e, n) = score::overs_error(overs, &s);
        (e, n, t.elapsed().as_secs_f32(), s)
    });
    let (mut e, mut n, mut cpu) = (0, 0, 0.0);
    for (j, r) in jobs.iter().zip(&res) {
        if std::env::var("VERBOSE").is_ok() {
            println!("{} {:+.0}: {:.3}\n  want {}\n  got  {}", j.0.file_name().unwrap().to_string_lossy(), j.2, r.0 as f32 / r.1.max(1) as f32, j.3.join(" | "), score::normalize(&r.3));
        }
        e += r.0;
        n += r.1;
        cpu += r.2;
    }
    println!("REAL: {:.4}  ({} chars, {} signals, decode cpu {:.0} s, wall {:.0} s)", e as f32 / n as f32, n, jobs.len(), cpu, t0.elapsed().as_secs_f32());
}

/// Weak synthetic overs (QSO text from a different generator than the model's corpus).
fn synth(p: &Params) {
    let snrs = [6.0, 3.0, 0.0, -2.0];
    let mut jobs = Vec::new();
    for (si, &snr) in snrs.iter().enumerate() {
        for &wpm in &[18.0, 24.0, 30.0] {
            for seed in 0..6u64 {
                jobs.push((si, snr, wpm, seed));
            }
        }
    }
    const CALLS: &[&str] = &["yb1jcd", "9v1zv", "jf3bfs", "dl1abc", "k3lr", "ea5jlj", "ok1rr", "w1aw", "ua9cdc", "pa3gcu"];
    let res = par(&jobs, |&(_, snr, wpm, seed)| {
        let mut rng = Rng::new(seed * 7919 + wpm as u64 + 99);
        let mut overs = Vec::new();
        for _ in 0..5 {
            let c = *rng.pick(CALLS);
            let o = *rng.pick(CALLS);
            overs.push(match (rng.uniform() * 6.0) as u32 {
                0 => format!("cq cq de {c} {c} k"),
                1 => format!("test {c}"),
                2 => format!("{o} de {c} ur 599 599 name bob qth berlin hw?"),
                3 => format!("{o} 5nn tu"),
                4 => format!("r tnx fer qso 73 es gl"),
                _ => format!("{o} de {c} r tnx 73 k"),
            });
        }
        let text = overs.join(" | ");
        let mut s = Signal::new(&text, wpm, 300.0);
        s.fist.jitter = 0.08;
        s.fist.drift = 0.05;
        s.fist.dah = 2.8 + 0.5 * rng.uniform();
        s.fist.pause_s = 1.2 + 1.8 * rng.uniform();
        s.fade_db = if seed % 2 == 0 { 12.0 } else { 0.0 };
        s.fade_period_s = 3.0 + 4.0 * rng.uniform();
        let iq = gen::render(&[s], 8000, snr, seed + 11);
        let out = decode(&iq, 8000, 300.0, p);
        let t = score::normalize(&text.replace('|', " "));
        (score::best_match_distance(&t, &score::normalize(&out)), t.chars().count())
    });
    let mut cell = vec![(0usize, 0usize); snrs.len()];
    for (j, r) in jobs.iter().zip(&res) {
        cell[j.0].0 += r.0;
        cell[j.0].1 += r.1;
    }
    let all: (usize, usize) = cell.iter().fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1));
    print!("SYNTH:");
    for (i, c) in cell.iter().enumerate() {
        print!("  {:+}dB {:.4}", snrs[i], c.0 as f32 / c.1 as f32);
    }
    println!("  all {:.4}", all.0 as f32 / all.1 as f32);
}

fn main() {
    let what = std::env::args().nth(1).unwrap_or("all".into());
    let dir = std::env::args().nth(2).unwrap_or("/private/tmp/sdrainer/pipeline/testdata".into());
    let p = Params::default();
    let _ = cwdecode::lm::model();
    if what == "synth" || what == "all" {
        synth(&p);
    }
    if what == "real" || what == "all" {
        real(&dir, &p);
    }
}

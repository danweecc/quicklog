//! Decode-quality bench: synthetic CW at several SNRs, and real band recordings.
//!
//! cargo run --release -p cwdecode --features tune --example bench -- [synth/real/all] [recordings dir]
use cwdecode::classic::Classic;
use cwdecode::dsp::C32;
use cwdecode::frontend::Channel;
use cwdecode::gen::{self, Rng, Signal};
use cwdecode::levels::Levels;
use cwdecode::score;
use cwdecode::soft::{Params, Soft};
use cwdecode::spectrum::Spectrum;
use std::time::Instant;

fn decode(iq: &[C32], rate: u32, freq: f64, filter_ms: usize, params: &Params) -> (String, String) {
    let mut ch = Channel::new(rate, freq, filter_ms);
    if let Some(hz) = std::env::var("NARROW").ok().and_then(|v| v.parse::<f64>().ok()) {
        let len = std::env::var("NARROW_LEN").ok().and_then(|v| v.parse().ok()).unwrap_or(121);
        ch.set_narrow(hz, len);
    }
    if let Some(ms) = std::env::var("GAUSS").ok().and_then(|v| v.parse::<f64>().ok()) {
        ch.set_gaussian(ms);
    }
    let mut classic = Classic::new();
    let mut levels = Levels::new();
    levels.fade_mix = std::env::var("FADE").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let mut soft = Soft::new(params.clone());
    let bank = std::env::var("NOBANK").is_err();
    ch.process(iq, |a| {
        classic.push(a);
        if !bank {
            levels.key = soft.key_down();
            levels.unit = soft.unit();
            levels.push(a);
            soft.push(levels.llr(a));
        }
    });
    classic.finish();
    if bank {
        let mut d = cwdecode::decoder::Decoder::new(rate, freq, params.clone());
        d.process(iq);
        // POST=split: spaced into words; POST=correct: also words corrected by context.
        let post = std::env::var("POST").unwrap_or_default();
        if !post.is_empty() {
            let line = d.text_shown(usize::MAX);
            let line = cwdecode::present::lost_elements(&line, &|_| false);
            let line = cwdecode::words::split_words(&line, &|_| false);
            let line = if post == "correct" {
                let calls = cwdecode::context::repeated_calls(&[line.clone()]);
                cwdecode::context::correct(&line, &calls, &|_| false).0
            } else {
                line
            };
            return (classic.text.clone(), line.iter().map(|c| c.0).collect());
        }
        return (classic.text.clone(), d.text());
    }
    (classic.text.clone(), soft.text())
}

fn params_from_env() -> Params {
    let mut p = Params::default();
    let get = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok());
    if let Some(v) = get("EVIDENCE") { p.evidence = v; }
    if let Some(v) = get("BEAM") { p.beam = v as usize; }
    if let Some(v) = get("MARK_SPREAD") { p.mark_spread = v; }
    if let Some(v) = get("GAP_SPREAD") { p.gap_spread = v; }
    if let Some(v) = get("FOLLOW_MARK") { p.follow_mark = v; }
    if let Some(v) = get("FOLLOW_GAP") { p.follow_gap = v; }
    if let Some(v) = get("PER_SPEED") { p.per_speed = v as usize; }
    if let Some(v) = get("RESPAWN") { p.respawn = v; }
    if let Some(v) = get("UNIT_MIN") { p.unit_min = v; }
    if let Some(v) = get("PAUSE_TAU") { p.pause_tau = v; }
    p
}

fn filter_ms() -> usize {
    std::env::var("FILTER_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(20)
}

fn synth() {
    let p = params_from_env();
    let snrs: Vec<f64> = std::env::var("SNRS").map(|v| v.split(",").filter_map(|x| x.parse().ok()).collect()).unwrap_or(vec![20.0, 14.0, 10.0, 8.0, 6.0, 4.0, 2.0, 0.0, -2.0]);
    let speeds = [16.0, 24.0, 32.0];
    let seeds = std::env::var("SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(3u64);
    println!("Synthetic: SNR in 500 Hz, jitter 8%, speed drift ±10%/word, dah 2.7-3.5, filter {} ms", filter_ms());
    println!("{:>6}  {:>8}  {:>8}", "SNR dB", "classic", "soft");
    for &snr in &snrs {
        let (mut ec, mut es, mut n) = (0, 0, 0);
        for &wpm in &speeds {
            for seed in 0..seeds {
                let mut rng = Rng::new(seed * 1000 + wpm as u64);
                let text = gen::ham_text(&mut rng, 12);
                let mut s = Signal::new(&text, wpm, 300.0);
                s.fist.jitter = 0.08;
                s.fist.drift = 0.1;
                s.fist.dah = 2.7 + 0.8 * rng.uniform();
                if let Some(db) = std::env::var("QSB_DB").ok().and_then(|v| v.parse().ok()) {
                    s.fade_db = db;
                    s.fade_period_s = std::env::var("QSB_S").ok().and_then(|v| v.parse().ok()).unwrap_or(1.5);
                }
                let iq = gen::render(&[s], 8000, snr, seed + 7);
                let (c, so) = decode(&iq, 8000, 300.0, filter_ms(), &p);
                let t = score::normalize(&text);
                ec += score::best_match_distance(&t, &score::normalize(&c));
                es += score::best_match_distance(&t, &score::normalize(&so));
                n += t.chars().count();
                if std::env::var("VERBOSE").is_ok() {
                    println!("  {snr} {wpm}\n    sent {t}\n    clas {}\n    soft {}", score::normalize(&c), score::normalize(&so));
                }
            }
        }
        println!("{:>6.0}  {:>8.3}  {:>8.3}", snr, ec as f32 / n as f32, es as f32 / n as f32);
    }
}

/// Overs with pauses between them, as on the air: QSB and semi break-in clipping of the
/// first element after each pause, alone and together.
fn overs() {
    let p = params_from_env();
    let snrs: Vec<f64> = std::env::var("SNRS").map(|v| v.split(",").filter_map(|x| x.parse().ok()).collect()).unwrap_or(vec![10.0, 6.0, 3.0, 0.0]);
    let speeds = [18.0, 24.0, 30.0];
    let seeds = std::env::var("SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(3u64);
    const CALLS: &[&str] = &["yb1jcd", "9v1zv", "jf3bfs", "dl1abc", "k3lr", "ea5jlj", "ok1rr", "w1aw"];
    // (name, fade dB, clip ms)
    let cases = [("plain", 0.0, 0.0), ("qsb", 15.0, 0.0), ("clip", 0.0, 45.0), ("qsb+clip", 15.0, 45.0)];
    println!("Overs with pauses of 1.2-3 s; QSB 15 dB over 3-7 s; clip 45 ms after 0.8 s key-up");
    print!("{:>6}", "SNR dB");
    for c in &cases {
        print!("  {:>17}", c.0);
    }
    println!("\n{:>6}{}", "", "  classic     soft".repeat(cases.len()));
    // Every (SNR, case, speed, seed) on its own, spread over the cores.
    let mut jobs = Vec::new();
    for si in 0..snrs.len() {
        for ci in 0..cases.len() {
            for &wpm in &speeds {
                for seed in 0..seeds {
                    jobs.push((si, ci, wpm, seed));
                }
            }
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(vec![(0usize, 0usize, 0usize); jobs.len()]);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(&(si, ci, wpm, seed)) = jobs.get(j) else { break };
                let (name, fade, clip) = cases[ci];
                let snr = snrs[si];
                let mut rng = Rng::new(seed * 7919 + wpm as u64);
                let mut overs = Vec::new();
                for _ in 0..5 {
                    let c = *rng.pick(CALLS);
                    let o = *rng.pick(CALLS);
                    overs.push(match (rng.uniform() * 5.0) as u32 {
                        0 => format!("cq cq de {c} {c} k"),
                        1 => format!("test {c}"),
                        2 => format!("cq test {c} {c}"),
                        3 => format!("{o} 5nn tu"),
                        _ => format!("{o} de {c} r tnx 73 k"),
                    });
                }
                let text = overs.join(" | ");
                let mut s = Signal::new(&text, wpm, 300.0);
                s.fist.jitter = 0.08;
                s.fist.drift = 0.05;
                s.fist.dah = 2.8 + 0.5 * rng.uniform();
                s.fist.pause_s = 1.2 + 1.8 * rng.uniform();
                s.fade_db = fade;
                s.fade_period_s = 3.0 + 4.0 * rng.uniform();
                s.clip_after_s = 0.8;
                s.clip_s = clip / 1000.0;
                let iq = gen::render(&[s], 8000, snr, seed + 11);
                let (c, so) = decode(&iq, 8000, 300.0, filter_ms(), &p);
                let t = score::normalize(&text.replace('|', " "));
                let r = (score::best_match_distance(&t, &score::normalize(&c)), score::best_match_distance(&t, &score::normalize(&so)), t.chars().count());
                if std::env::var("VERBOSE").is_ok() {
                    println!("  {name} {snr} {wpm}\n    sent {t}\n    clas {}\n    soft {}", score::normalize(&c), score::normalize(&so));
                }
                results.lock().unwrap()[j] = r;
            });
        }
    });
    let results = results.into_inner().unwrap();
    let mut cell = vec![vec![(0usize, 0usize, 0usize); cases.len()]; snrs.len()];
    for (&(si, ci, _, _), r) in jobs.iter().zip(&results) {
        let c = &mut cell[si][ci];
        c.0 += r.0;
        c.1 += r.1;
        c.2 += r.2;
    }
    let mut total = vec![(0usize, 0usize, 0usize); cases.len()];
    for (si, &snr) in snrs.iter().enumerate() {
        print!("{:>6.0}", snr);
        for (ci, c) in cell[si].iter().enumerate() {
            total[ci].0 += c.0;
            total[ci].1 += c.1;
            total[ci].2 += c.2;
            print!("  {:>7.3}  {:>7.3}", c.0 as f32 / c.2 as f32, c.1 as f32 / c.2 as f32);
        }
        println!();
    }
    print!("{:>6}", "all");
    for t in &total {
        print!("  {:>7.3}  {:>7.3}", t.0 as f32 / t.2 as f32, t.1 as f32 / t.2 as f32);
    }
    println!();
}

/// The overs of the `overs` bench under QSB of several depths and periods (soft decoder
/// only): `QSB_DBS` (default 10,15,20) by `QSB_PS` (default 1,3,8 s), at `SNRS`. Also the
/// error before the squelch (raw), to see what the squelch hides.
fn qsb() {
    let p = params_from_env();
    let list = |k: &str, d: &[f64]| std::env::var(k).map(|v| v.split(",").filter_map(|x| x.parse().ok()).collect()).unwrap_or(d.to_vec());
    let snrs = list("SNRS", &[10.0, 6.0, 3.0, 0.0]);
    let dbs = list("QSB_DBS", &[10.0, 15.0, 20.0]);
    let periods = list("QSB_PS", &[1.0, 3.0, 8.0]);
    let speeds = [18.0, 24.0, 30.0];
    let seeds = std::env::var("SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(3u64);
    const CALLS: &[&str] = &["yb1jcd", "9v1zv", "jf3bfs", "dl1abc", "k3lr", "ea5jlj", "ok1rr", "w1aw"];
    let mut jobs = Vec::new();
    for si in 0..snrs.len() {
        for di in 0..dbs.len() {
            for pi in 0..periods.len() {
                for &wpm in &speeds {
                    for seed in 0..seeds {
                        jobs.push((si, di, pi, wpm, seed));
                    }
                }
            }
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(vec![(0usize, 0usize, 0usize); jobs.len()]);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let t0 = Instant::now();
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(&(si, di, pi, wpm, seed)) = jobs.get(j) else { break };
                let mut rng = Rng::new(seed * 7919 + wpm as u64);
                let mut overs = Vec::new();
                for _ in 0..5 {
                    let c = *rng.pick(CALLS);
                    let o = *rng.pick(CALLS);
                    overs.push(match (rng.uniform() * 5.0) as u32 {
                        0 => format!("cq cq de {c} {c} k"),
                        1 => format!("test {c}"),
                        2 => format!("cq test {c} {c}"),
                        3 => format!("{o} 5nn tu"),
                        _ => format!("{o} de {c} r tnx 73 k"),
                    });
                }
                let text = overs.join(" | ");
                let mut s = Signal::new(&text, wpm, 300.0);
                s.fist.jitter = 0.08;
                s.fist.drift = 0.05;
                s.fist.dah = 2.8 + 0.5 * rng.uniform();
                s.fist.pause_s = 1.2 + 1.8 * rng.uniform();
                s.fade_db = dbs[di];
                // A little off the nominal period, so the fades fall differently each run.
                s.fade_period_s = periods[pi] * (0.85 + 0.3 * rng.uniform());
                let (db, per) = (s.fade_db, s.fade_period_s);
                let iq = gen::render(&[s], 8000, snrs[si], seed + 11);
                let mut d = cwdecode::decoder::Decoder::new(8000, 300.0, p.clone());
                // ORACLE=<delay s>: the levels are told the true mark amplitude.
                if let Some(delay) = std::env::var("ORACLE").ok().and_then(|v| v.parse::<f64>().ok()) {
                    d.oracle = Some(Box::new(move |t: f64| {
                        let t = (t - delay).max(0.0);
                        10f64.powf(-db / 20.0 * (0.5 - 0.5 * (2.0 * std::f64::consts::PI * t / per).cos())) as f32
                    }));
                }
                d.process(&iq);
                let t = score::normalize(&text.replace('|', " "));
                let (so, raw) = (d.text(), d.raw_text());
                let r = (score::best_match_distance(&t, &score::normalize(&so)), score::best_match_distance(&t, &score::normalize(&raw)), t.chars().count());
                if std::env::var("VERBOSE").is_ok() {
                    println!("  {} dB {} s snr {} {wpm} wpm\n    sent {t}\n    soft {}\n    raw  {}", dbs[di], periods[pi], snrs[si], score::normalize(&so), score::normalize(&raw));
                }
                results.lock().unwrap()[j] = r;
            });
        }
    });
    let results = results.into_inner().unwrap();
    let mut cell = vec![vec![vec![(0usize, 0usize, 0usize); periods.len()]; dbs.len()]; snrs.len()];
    for (&(si, di, pi, _, _), r) in jobs.iter().zip(&results) {
        let c = &mut cell[si][di][pi];
        c.0 += r.0;
        c.1 += r.1;
        c.2 += r.2;
    }
    println!("QSB overs, soft CER (raw before squelch), {:.1} s", t0.elapsed().as_secs_f32());
    print!("{:>6}", "SNR dB");
    for &db in &dbs {
        for &per in &periods {
            print!("  {:>13}", format!("{db:.0}dB/{per:.0}s"));
        }
    }
    println!();
    let mut total = vec![vec![(0usize, 0usize, 0usize); periods.len()]; dbs.len()];
    let mut all = (0usize, 0usize, 0usize);
    for (si, &snr) in snrs.iter().enumerate() {
        print!("{:>6.0}", snr);
        for di in 0..dbs.len() {
            for pi in 0..periods.len() {
                let c = cell[si][di][pi];
                let t = &mut total[di][pi];
                t.0 += c.0;
                t.1 += c.1;
                t.2 += c.2;
                print!("  {:>5.3} ({:>5.3})", c.0 as f32 / c.2 as f32, c.1 as f32 / c.2 as f32);
            }
        }
        println!();
    }
    print!("{:>6}", "all");
    for di in 0..dbs.len() {
        for pi in 0..periods.len() {
            let t = total[di][pi];
            all.0 += t.0;
            all.1 += t.1;
            all.2 += t.2;
            print!("  {:>5.3} ({:>5.3})", t.0 as f32 / t.2 as f32, t.1 as f32 / t.2 as f32);
        }
    }
    println!("\nQSB ALL: soft {:.3}  raw {:.3}", all.0 as f32 / all.2 as f32, all.1 as f32 / all.2 as f32);
}

fn real(dir: &str) {
    let p = params_from_env();
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    let only = std::env::var("ONLY").ok();
    let (mut tc, mut ts, mut tn) = (0, 0, 0);
    for f in files.iter().filter(|f| f.extension().map(|e| e == "iq").unwrap_or(false)) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        if let Some(o) = &only {
            if !name.contains(o.as_str()) {
                continue;
            }
        }
        let trans: Vec<_> = files
            .iter()
            .filter(|t| {
                let n = t.file_name().unwrap().to_string_lossy();
                n.starts_with(&format!("{name}_")) && n.ends_with(".txt")
            })
            .filter_map(|t| {
                let text = std::fs::read_to_string(t).ok()?;
                let overs: Vec<String> = text
                    .lines()
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    .map(score::normalize)
                    .collect();
                if overs.is_empty() {
                    return None;
                }
                let n = t.file_name().unwrap().to_string_lossy().to_string();
                let off: f64 = n.trim_end_matches(".txt").rsplit('_').next()?.parse().ok()?;
                Some((off, overs))
            })
            .collect();
        if trans.is_empty() {
            continue;
        }
        let rate: u32 = if name.contains("_48k") { 48000 } else if name.contains("_12k") { 12000 } else { continue };
        let bytes = std::fs::read(f).unwrap();
        let iq: Vec<C32> = bytes
            .chunks_exact(8)
            .map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap())))
            .collect();
        let mut sp = Spectrum::new(if rate == 48000 { 16384 } else { 4096 }, rate);
        sp.push(&iq, 0.0);
        println!("{name}: {:.0} s", iq.len() as f32 / rate as f32);
        let (mut fc, mut fs, mut fnn) = (0, 0, 0);
        for (off, overs) in &trans {
            let freq = sp.peak_near(*off as f32, 40.0) as f64;
            let t0 = Instant::now();
            let (c, s) = decode(&iq, rate, freq, filter_ms(), &p);
            let (cc, n) = score::overs_error(overs, &c);
            let (cs, _) = score::overs_error(overs, &s);
            println!(
                "  {:>+7.0} Hz (peak {:>+7.1})  classic {:.3}  soft {:.3}  ({} ms)",
                off,
                freq,
                cc as f32 / n as f32,
                cs as f32 / n as f32,
                t0.elapsed().as_millis()
            );
            if std::env::var("VERBOSE").is_ok() {
                println!("      want {}\n      clas {}\n      soft {}", overs.join(" | "), score::normalize(&c), score::normalize(&s));
            }
            fc += cc;
            fs += cs;
            fnn += n;
        }
        println!("  file: classic {:.3}  soft {:.3}", fc as f32 / fnn as f32, fs as f32 / fnn as f32);
        tc += fc;
        ts += fs;
        tn += fnn;
    }
    println!("ALL: classic {:.3}  soft {:.3}  ({} chars)", tc as f32 / tn as f32, ts as f32 / tn as f32, tn);
}

fn main() {
    let what = std::env::args().nth(1).unwrap_or("all".into());
    let dir = std::env::args().nth(2).unwrap_or("/tmp/claude-0/ref/sdrainer/pipeline/testdata".into());
    if what == "synth" || what == "all" {
        synth();
    }
    if what == "overs" || what == "all" {
        overs();
    }
    if what == "qsb" {
        qsb();
    }
    if what == "real" || what == "all" {
        real(&dir);
    }
}

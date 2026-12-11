//! Training and test data for the neural signal layer (prototype): synthetic CW rendered
//! as I/Q, mixed to a 1 kHz baseband at the decoder's channel (with a small tuning error),
//! written as clips of complex f32 with their text; and the same baseband for every
//! transcribed signal of the real recordings.
//!
//! cargo run --release -p cwdecode --example nndata -- synth <out dir> <clips> <seed>
//! cargo run --release -p cwdecode --example nndata -- real <out dir> [recordings dir]
use cwdecode::dsp::C32;
use cwdecode::frontend::Channel;
use cwdecode::gen::{self, Rng, Signal};
use cwdecode::score;
use cwdecode::spectrum::Spectrum;
use std::io::Write;

/// Clip length, seconds (NN_CLIP, default 16).
fn clip_s() -> usize {
    std::env::var("NN_CLIP").ok().and_then(|v| v.parse().ok()).unwrap_or(16)
}

fn baseband(iq: &[C32], rate: u32, freq: f64) -> Vec<C32> {
    let mut ch = Channel::new(rate, freq, 20);
    let mut v = Vec::with_capacity(iq.len() / (rate as usize / 1000) + 1);
    ch.baseband(iq, |s| v.push(s));
    v
}

fn write_c32(f: &mut impl Write, v: &[C32]) {
    let mut b = Vec::with_capacity(v.len() * 8);
    for s in v {
        b.extend_from_slice(&s.re.to_le_bytes());
        b.extend_from_slice(&s.im.to_le_bytes());
    }
    f.write_all(&b).unwrap();
}

fn random_text(rng: &mut Rng, chars: usize) -> String {
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789/?";
    let mut s = String::new();
    while s.len() < chars {
        let n = 1 + (rng.uniform() * 6.0) as usize;
        for _ in 0..n {
            s.push(*rng.pick(A) as char);
        }
        s.push(' ');
    }
    s.trim().to_string()
}

/// Non-CW interference added to a rendered scene (amplitudes relative to the CW signal,
/// 1.0): a carrier, RTTY, static crashes, or bursts of wideband noise, near the channel.
fn interfere(iq: &mut [C32], rate: u32, centre: f64, rng: &mut Rng) {
    let n = iq.len();
    let dt = 1.0 / rate as f64;
    let kinds = 1 + (rng.uniform() * 2.0) as usize;
    for _ in 0..kinds {
        let amp = 10f64.powf(-0.5 + 1.5 * rng.uniform()); // 0.3 .. 10
        let off = (rng.uniform() - 0.5) * 400.0;
        let t0 = (rng.uniform() * n as f64 * 0.7) as usize;
        let len = ((0.2 + 0.8 * rng.uniform()) * (n - t0) as f64) as usize;
        let allowed: Vec<u32> = std::env::var("NN_V5K").map(|v| v.chars().filter_map(|c| c.to_digit(10)).collect()).unwrap_or(vec![0, 1, 2, 3]);
        match allowed[(rng.uniform() * allowed.len() as f64) as usize % allowed.len()] {
            0 => {
                // Carrier, sometimes slowly swept.
                let sweep = if rng.uniform() < 0.3 { (rng.uniform() - 0.5) * 40.0 } else { 0.0 };
                let mut ph = 0.0f64;
                // v8: carriers cover the whole clip (a carrier that switches on once looks like a dash).
                let (t0, len) = if std::env::var("NN_V8").is_ok() { (0, n) } else { (t0, len) };
                for i in t0..(t0 + len).min(n) {
                    let f = centre + off + sweep * (i - t0) as f64 * dt;
                    ph += 2.0 * std::f64::consts::PI * f * dt;
                    iq[i] += C32::new((amp * ph.cos()) as f32, (amp * ph.sin()) as f32);
                }
            }
            1 => {
                // RTTY: 45.45 baud, 170 Hz shift.
                let baud = if rng.uniform() < 0.7 { 45.45 } else { 50.0 + 250.0 * rng.uniform() };
                let per = (rate as f64 / baud) as usize;
                let mut ph = 0.0f64;
                let mut bit = 0.0;
                for (k, i) in (t0..(t0 + len).min(n)).enumerate() {
                    if k % per == 0 {
                        bit = if rng.uniform() < 0.5 { -85.0 } else { 85.0 };
                    }
                    ph += 2.0 * std::f64::consts::PI * (centre + off + bit) * dt;
                    iq[i] += C32::new((amp * ph.cos()) as f32, (amp * ph.sin()) as f32);
                }
            }
            2 => {
                // Static crashes: short decaying impulses.
                let per_s = 1.0 + 15.0 * rng.uniform();
                for i in t0..(t0 + len).min(n) {
                    if rng.uniform() < per_s * dt {
                        let a = amp * 5.0 * rng.uniform();
                        let tau = (0.002 + 0.02 * rng.uniform()) * rate as f64;
                        for j in 0..(5.0 * tau) as usize {
                            if i + j >= n {
                                break;
                            }
                            let e = a * (-(j as f64) / tau).exp();
                            iq[i + j] += C32::new((e * rng.normal()) as f32, (e * rng.normal()) as f32);
                        }
                    }
                }
            }
            _ => {
                // Bursts of wideband noise (a digital signal or a neighbour's splatter).
                let mut i = t0;
                while i < (t0 + len).min(n) {
                    let on = ((0.1 + 1.5 * rng.uniform()) * rate as f64) as usize;
                    let a = amp * 0.3;
                    for j in i..(i + on).min(n) {
                        iq[j] += C32::new((a * rng.normal()) as f32, (a * rng.normal()) as f32);
                    }
                    i += on + ((0.1 + 2.0 * rng.uniform()) * rate as f64) as usize;
                }
            }
        }
    }
}

fn synth(dir: &str, clips: usize, seed: u64) {
    std::fs::create_dir_all(dir).unwrap();
    let mut data = std::io::BufWriter::new(std::fs::File::create(format!("{dir}/clips.c32")).unwrap());
    let mut labels = std::fs::File::create(format!("{dir}/labels.txt")).unwrap();
    let mut rng = Rng::new(seed);
    let mut made = 0;
    while made < clips {
        let wpm = if std::env::var("NN_V6").is_ok() { 12.0 + 45.0 * rng.uniform() } else if std::env::var("NN_V2").is_ok() { 12.0 + 40.0 * rng.uniform() } else { 12.0 + 30.0 * rng.uniform() };
        // Units in the clip: about 10 per character with its gap; 1.2/wpm s each.
        let unit = 1.2 / wpm;
        // v9: long clips (15-30 s), several overs of one QSO or contest run, so the network
        // hears whole exchanges: more context per decision.
        let v9 = std::env::var("NN_V9").is_ok();
        let target_s = if v9 { 15.0 + 15.0 * rng.uniform() } else { 3.0 + 11.0 * rng.uniform() };
        let chars = ((target_s / unit) / 10.0) as usize;
        let text = if rng.uniform() < if v9 { 0.08 } else { 0.25 } {
            random_text(&mut rng, chars.max(3))
        } else {
            let mut c = cwdecode::lm::corpus(&mut rng, if v9 { 10 } else { 3 });
            c.truncate(chars.max(3).min(c.len()));
            // Whole words only.
            if let Some(i) = c.rfind(' ') {
                if i > 2 {
                    c.truncate(i);
                }
            }
            c.trim().to_string()
        };
        if text.is_empty() {
            continue;
        }
        // Sometimes an over break inside.
        let text = if rng.uniform() < 0.25 {
            let words: Vec<&str> = text.split(' ').collect();
            let k = (rng.uniform() * words.len() as f64) as usize;
            if k > 0 && k < words.len() { format!("{} | {}", words[..k].join(" "), words[k..].join(" ")) } else { text }
        } else {
            text
        };
        // v10: half the senders key by hand, badly: uneven elements and gaps, speed that
        // wanders from word to word, and now and then a pause inside a word or two words
        // run together (the label keeps the proper spacing).
        let hand = std::env::var("NN_V10").is_ok() && rng.uniform() < 0.5;
        let keyed = if hand {
            let mut k = String::new();
            for (i, w) in text.split(' ').enumerate() {
                if i > 0 {
                    if rng.uniform() < 0.08 && w != "|" && !k.ends_with('|') { } else { k.push(' '); }
                }
                if w.len() >= 4 && rng.uniform() < 0.12 {
                    let j = 1 + (rng.uniform() * (w.len() - 1) as f64) as usize % (w.len() - 1);
                    if w.is_char_boundary(j) { k.push_str(&w[..j]); k.push(' '); k.push_str(&w[j..]); continue; }
                }
                k.push_str(w);
            }
            k
        } else {
            text.clone()
        };
        let mut s = Signal::new(&keyed, wpm, 300.0);
        s.start_s = 0.2 + 1.0 * rng.uniform();
        s.fist.jitter = 0.03 + 0.12 * rng.uniform();
        s.fist.dah = 2.6 + 1.0 * rng.uniform();
        s.fist.spacing = 0.9 + 0.5 * rng.uniform();
        s.fist.drift = 0.1 * rng.uniform();
        if hand {
            s.fist.jitter = 0.10 + 0.20 * rng.uniform();
            s.fist.dah = 2.2 + 2.3 * rng.uniform();
            s.fist.spacing = 0.7 + 1.3 * rng.uniform();
            s.fist.drift = 0.10 + 0.25 * rng.uniform();
        }
        s.fist.pause_s = 0.8 + 1.5 * rng.uniform();
        if rng.uniform() < 0.4 {
            s.fade_db = 20.0 * rng.uniform();
            s.fade_period_s = 1.0 + 6.0 * rng.uniform();
        }
        if rng.uniform() < 0.1 {
            s.drop = 0.1;
            s.drop_amp = (0.0, 0.3);
        }
        if rng.uniform() < 0.15 {
            s.clip_after_s = 0.6;
            s.clip_s = 0.05 * rng.uniform();
        }
        s.drift_hz_s = (rng.uniform() - 0.5) * 0.6;
        // v2: some clips have no signal on the channel (noise, or only a neighbour), so the
        // network learns to print nothing there.
        let empty = std::env::var("NN_V2").is_ok() && rng.uniform() < 0.15;
        if empty {
            s.amp = 0.0;
        }
        // v11: a carrier on the channel (someone tuning up, a birdie, a carrier that wanders)
        // has its own symbol, `~`, one per 2 s of it: the network has a better reading for it
        // than a string of zeros, and the decoder doesn't show it. Alone, or before an over.
        let mut carrier: Option<(f64, f64)> = None;
        let mut carrier_only = false;
        if std::env::var("NN_V11").is_ok() && rng.uniform() < 0.2 {
            let clip = clip_s() as f64;
            if empty || rng.uniform() < 0.4 {
                let t0 = if rng.uniform() < 0.5 { 0.0 } else { 4.0 * rng.uniform() };
                let t1 = if rng.uniform() < 0.5 { clip } else { t0 + 3.0 + rng.uniform() * (clip - t0 - 3.0) };
                carrier = Some((t0, t1));
                carrier_only = true;
                s.amp = 0.0;
            } else {
                let len = 1.5 + 4.0 * rng.uniform();
                carrier = Some((0.2, 0.2 + len));
                s.start_s = 0.2 + len + 0.3 + 0.7 * rng.uniform();
            }
        }
        let mut sigs = vec![s];
        // A neighbour now and then.
        if rng.uniform() < if empty { 0.6 } else { 0.2 } {
            let other = cwdecode::lm::corpus(&mut rng, 2);
            let mut o = Signal::new(&other, 15.0 + 20.0 * rng.uniform(), 300.0 + (if rng.uniform() < 0.5 { -1.0 } else { 1.0 }) * (60.0 + 300.0 * rng.uniform()));
            o.amp = 0.3 + 1.5 * rng.uniform();
            o.start_s = 0.0;
            sigs.push(o);
        }
        // v4: contest-style crowding: up to two neighbours, up to 30 dB stronger, 40-400 Hz away.
        if std::env::var("NN_V4").is_ok() {
            for _ in 0..2 {
                if rng.uniform() < 0.3 {
                    let other = cwdecode::lm::corpus(&mut rng, 2);
                    let off = (if rng.uniform() < 0.5 { -1.0 } else { 1.0 }) * (if std::env::var("NN_V7").is_ok() { 150.0 + 250.0 * rng.uniform() } else { 40.0 + 360.0 * rng.uniform() });
                    let mut o = Signal::new(&other, 18.0 + 22.0 * rng.uniform(), 300.0 + off);
                    o.amp = 10f64.powf(1.5 * rng.uniform());
                    o.start_s = 2.0 * rng.uniform();
                    o.fist.jitter = 0.03 + 0.08 * rng.uniform();
                    sigs.push(o);
                }
            }
        }
        let (_, end) = gen::keying(&sigs[0].text.clone(), &sigs[0].fist, sigs[0].start_s, &mut Rng::new(1));
        if end > clip_s() as f64 - 0.5 {
            continue;
        }
        // A silent signal at the end, so the noise runs the whole clip.
        let mut pad = Signal::new("e", 30.0, 300.0);
        pad.amp = 0.0;
        pad.start_s = clip_s() as f64 - 0.9;
        sigs.push(pad);
        // v3: half the clips deep in the noise (-20..0 dB in 500 Hz), where a patient ear
        // still copies a repeating CQ.
        let snr = if std::env::var("NN_V6").is_ok() {
            // v6: deep noise didn't pay; very strong signals (BG7SSK) do: -10..+40 dB.
            if rng.uniform() < 0.2 { 22.0 + 18.0 * rng.uniform() } else { -10.0 + 32.0 * rng.uniform() }
        } else if std::env::var("NN_V3").is_ok() {
            if rng.uniform() < 0.5 { -20.0 + 20.0 * rng.uniform() } else { -5.0 + 27.0 * rng.uniform() }
        } else {
            -8.0 + 30.0 * rng.uniform()
        };
        let mut iq = gen::render(&sigs, 8000, snr, rng.next_u64());
        if std::env::var("NN_V5").is_ok() && rng.uniform() < if empty { 0.7 } else { 0.35 } {
            interfere(&mut iq, 8000, 300.0, &mut rng);
        }
        let mut tildes = String::new();
        if let Some((t0, t1)) = carrier {
            // Carrier SNR 0..30 dB on the scale the signals are rendered on.
            let amp = 10f64.powf((30.0 * rng.uniform() - snr) / 20.0);
            let off = (rng.uniform() - 0.5) * 50.0;
            let kind = rng.uniform();
            let sweep = if kind < 0.25 { (rng.uniform() - 0.5) * 8.0 } else { 0.0 };
            let wander = kind >= 0.25 && kind < 0.5;
            let flutter = if rng.uniform() < 0.3 { (0.3 + 3.0 * rng.uniform(), 0.2 + 0.6 * rng.uniform()) } else { (0.0, 0.0) };
            let dt = 1.0 / 8000.0;
            let (mut ph, mut fw) = (0.0f64, 0.0f64);
            let (a, b) = ((t0 * 8000.0) as usize, ((t1 * 8000.0) as usize).min(iq.len()));
            for i in a..b {
                let t = (i - a) as f64 * dt;
                if wander && i % 80 == 0 {
                    fw = (fw + rng.normal() * 0.8).clamp(-15.0, 15.0);
                }
                let f = 300.0 + off + sweep * t + fw;
                ph += 2.0 * std::f64::consts::PI * f * dt;
                let g = amp * (1.0 - flutter.1 * (0.5 + 0.5 * (2.0 * std::f64::consts::PI * flutter.0 * t).sin()));
                iq[i] += C32::new((g * ph.cos()) as f32, (g * ph.sin()) as f32);
            }
            let n = (((t1 - t0) / 2.0).round() as usize).max(1);
            tildes = vec!["~"; n].join(" ");
        }
        let tune_err = (rng.uniform() - 0.5) * 30.0;
        let mut bb = baseband(&iq, 8000, 300.0 + tune_err);
        bb.resize(clip_s() * 1000, C32::new(0.0, 0.0));
        write_c32(&mut data, &bb);
        let label = if empty || carrier_only { String::new() } else { score::normalize(&text.replace('|', " ")) };
        let label = score::normalize(&format!("{tildes} {label}"));
        writeln!(labels, "{}\t{:.1}\t{:.1}", label, snr, wpm).unwrap();
        made += 1;
    }
}

fn real(out: &str, dir: &str) {
    std::fs::create_dir_all(out).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    let mut index = std::fs::File::create(format!("{out}/index.txt")).unwrap();
    let mut k = 0;
    for f in files.iter().filter(|f| f.extension().map(|e| e == "iq").unwrap_or(false)) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let rate: u32 = if name.contains("_48k") { 48000 } else if name.contains("_12k") { 12000 } else { continue };
        let mut iq: Option<Vec<C32>> = None;
        for t in &files {
            let n = t.file_name().unwrap().to_string_lossy().to_string();
            if !(n.starts_with(&format!("{name}_")) && n.ends_with(".txt")) {
                continue;
            }
            let Some(off) = n.trim_end_matches(".txt").rsplit('_').next().and_then(|x| x.parse::<f64>().ok()) else { continue };
            let text = std::fs::read_to_string(t).unwrap();
            let overs: Vec<String> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).map(score::normalize).collect();
            if overs.is_empty() {
                continue;
            }
            let iq = iq.get_or_insert_with(|| {
                let bytes = std::fs::read(f).unwrap();
                bytes.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect()
            });
            let mut sp = Spectrum::new(if rate == 48000 { 16384 } else { 4096 }, rate);
            sp.push(iq, 0.0);
            let freq = sp.peak_near(off as f32, 40.0) as f64;
            let bb = baseband(iq, rate, freq);
            let mut fo = std::fs::File::create(format!("{out}/sig{k:03}.c32")).unwrap();
            write_c32(&mut fo, &bb);
            writeln!(index, "sig{k:03}\t{name}\t{off}\t{}", overs.join("|")).unwrap();
            k += 1;
        }
    }
    println!("{k} signals");
}

/// The weak synthetic overs of `lmbench synth`, same texts and seeds, as baseband, so the
/// network is scored on exactly the set the beam decoder is.
/// Hand-sent spacing faults: calls (from a list) keyed with a stray word gap inside
/// ("bh6 kok") or run into the word before ("debh6kok"); the labels are spaced properly.
fn gapbench(out: &str, calls: &str) {
    std::fs::create_dir_all(out).unwrap();
    let mut index = std::fs::File::create(format!("{out}/index.txt")).unwrap();
    let list: Vec<String> = std::fs::read_to_string(calls).unwrap().lines().map(|l| l.trim().to_string()).filter(|l| l.len() >= 4).collect();
    let mut k = 0;
    for &snr in &[6.0, 3.0, 0.0] {
        for &wpm in &[16.0f64, 22.0, 28.0] {
            for seed in 0..8u64 {
                let mut rng = Rng::new(seed * 104729 + wpm as u64 + 7);
                let (mut keyed, mut label) = (Vec::new(), Vec::new());
                for _ in 0..4 {
                    let c = list[(rng.uniform() * list.len() as f64) as usize % list.len()].clone();
                    let o = list[(rng.uniform() * list.len() as f64) as usize % list.len()].clone();
                    let split = |rng: &mut Rng, w: &str| -> String {
                        if rng.uniform() < 0.5 {
                            let i = 1 + (rng.uniform() * (w.len() - 1) as f64) as usize % (w.len() - 1);
                            format!("{} {}", &w[..i], &w[i..])
                        } else {
                            w.to_string()
                        }
                    };
                    let de = if rng.uniform() < 0.4 { format!("de{}", split(&mut rng, &c)) } else { format!("de {}", split(&mut rng, &c)) };
                    let (kt, lt) = match (rng.uniform() * 3.0) as u32 {
                        0 => (format!("cq cq {de} {} k", split(&mut rng, &c)), format!("cq cq de {c} {c} k")),
                        1 => (format!("{} {de} 5nn tu", split(&mut rng, &o)), format!("{o} de {c} 5nn tu")),
                        _ => (format!("{} {de} r tnx 73 k", split(&mut rng, &o)), format!("{o} de {c} r tnx 73 k")),
                    };
                    keyed.push(kt);
                    label.push(lt);
                }
                let mut s = Signal::new(&keyed.join(" | "), wpm, 300.0);
                s.fist.jitter = 0.08;
                s.fist.drift = 0.05;
                s.fist.dah = 2.8 + 0.5 * rng.uniform();
                s.fist.pause_s = 1.2 + 1.8 * rng.uniform();
                s.fade_db = if seed % 2 == 0 { 12.0 } else { 0.0 };
                s.fade_period_s = 3.0 + 4.0 * rng.uniform();
                let iq = gen::render(&[s], 8000, snr, seed + 31);
                let bb = baseband(&iq, 8000, 300.0);
                let mut fo = std::fs::File::create(format!("{out}/g{k:03}.c32")).unwrap();
                write_c32(&mut fo, &bb);
                writeln!(index, "g{k:03}	{snr}	{wpm}	{}", score::normalize(&label.join(" "))).unwrap();
                k += 1;
            }
        }
    }
    println!("{k} gap bench signals");
}

/// The classic decoder's key-down evidence for 1 kHz basebands: one value per 2 ms tick.
/// `llr <in.c32> <clip samples, 0 = whole file> <out.f32>`; clips are decoded one by one.
fn llr(inp: &str, clip: usize, out: &str) {
    let b = std::fs::read(inp).unwrap();
    let x: Vec<C32> = b.chunks_exact(8).map(|c| C32::new(f32::from_le_bytes(c[..4].try_into().unwrap()), f32::from_le_bytes(c[4..].try_into().unwrap()))).collect();
    let clip = if clip == 0 { x.len() } else { clip };
    let chunks: Vec<&[C32]> = x.chunks(clip).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let res = std::sync::Mutex::new(vec![Vec::new(); chunks.len()]);
    std::thread::scope(|sc| {
        for _ in 0..std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(c) = chunks.get(i) else { break };
                let mut d = cwdecode::decoder::Decoder::new(1000, 0.0, cwdecode::soft::Params::default());
                d.llr_log = Some(Vec::with_capacity(c.len() / 2));
                d.process(c);
                let mut v = d.llr_log.take().unwrap();
                v.resize(c.len() / 2, 0.0);
                res.lock().unwrap()[i] = v;
            });
        }
    });
    let mut f = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
    for v in res.into_inner().unwrap() {
        for y in v {
            f.write_all(&y.to_le_bytes()).unwrap();
        }
    }
}

fn bench(out: &str) {
    std::fs::create_dir_all(out).unwrap();
    let mut index = std::fs::File::create(format!("{out}/index.txt")).unwrap();
    const CALLS: &[&str] = &["yb1jcd", "9v1zv", "jf3bfs", "dl1abc", "k3lr", "ea5jlj", "ok1rr", "w1aw", "ua9cdc", "pa3gcu"];
    let mut k = 0;
    for &snr in &[6.0, 3.0, 0.0, -2.0] {
        for &wpm in &[18.0f64, 24.0, 30.0] {
            for seed in 0..6u64 {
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
                let bb = baseband(&iq, 8000, 300.0);
                let mut fo = std::fs::File::create(format!("{out}/b{k:03}.c32")).unwrap();
                write_c32(&mut fo, &bb);
                writeln!(index, "b{k:03}\t{snr}\t{wpm}\t{}", score::normalize(&text.replace('|', " "))).unwrap();
                k += 1;
            }
        }
    }
    println!("{k} bench signals");
}

/// Signals in a capture without transcripts: every carrier that stands out of the noise in
/// some 5 s block becomes a test signal. Writes its baseband (sigNNN.c32) and the soft
/// decoder's text with the language model on and off, for building transcripts by consensus.
/// nndata scan <capture.iq> <rate> <out dir> [min dB over noise]
fn scan(path: &str, rate: u32, out: &str, min_db: f32) {
    std::fs::create_dir_all(out).unwrap();
    let bytes = std::fs::read(path).unwrap();
    let iq: Vec<C32> = bytes.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    let size = if rate >= 48000 { 16384 } else { 4096 };
    let block = rate as usize * 5;
    let mut maxp: Vec<f32> = vec![0.0; size];
    let mut meds = Vec::new();
    let mut probe = Spectrum::new(size, rate);
    for chunk in iq.chunks(block) {
        let mut sp = Spectrum::new(size, rate);
        sp.push(chunk, 0.0);
        if sp.frames == 0 {
            continue;
        }
        let mut v = sp.power.clone();
        v.sort_by(|a, b| a.total_cmp(b));
        let med = v[v.len() / 2];
        meds.push(med);
        for (m, p) in maxp.iter_mut().zip(&sp.power) {
            *m = m.max(*p / med);
        }
    }
    let bin_hz = rate as f32 / size as f32;
    let excl = ((50.0 / bin_hz) as usize).max(1);
    let edge = (600.0 / bin_hz) as usize;
    let thr = 10f32.powf(min_db / 10.0);
    let mut peaks = Vec::new();
    for k in edge..size - edge {
        if maxp[k] < thr || (k.saturating_sub(excl)..=(k + excl).min(size - 1)).any(|j| maxp[j] > maxp[k]) {
            continue;
        }
        // Not the DC spike.
        if (k as isize - (size / 2) as isize).abs() < 3 {
            continue;
        }
        peaks.push(k);
    }
    probe.push(&iq[..iq.len().min(size)], 0.0);
    let name = std::path::Path::new(path).file_name().unwrap().to_string_lossy().to_string();
    let mut index = std::fs::File::create(format!("{out}/index.txt")).unwrap();
    let jobs: Vec<(usize, f64, f32)> = peaks.iter().enumerate().map(|(i, &k)| (i, probe.freq_of(k) as f64, 10.0 * maxp[k].log10())).collect();
    let res: Vec<(String, String)> = std::thread::scope(|sc| {
        let hs: Vec<_> = jobs.chunks(jobs.len().div_ceil(16).max(1)).map(|js| {
            let iq = &iq;
            sc.spawn(move || {
                js.iter().map(|&(i, f, _)| {
                    let bb = baseband(iq, rate, f);
                    let mut fo = std::fs::File::create(format!("{out}/sig{i:03}.c32")).unwrap();
                    write_c32(&mut fo, &bb);
                    let mut p = cwdecode::soft::Params::default();
                    let mut d = cwdecode::decoder::Decoder::new(rate, f, p.clone());
                    d.process(iq);
                    let off = score::normalize(&d.text());
                    p.lm = 0.3;
                    p.lm_key = 4;
                    let mut d = cwdecode::decoder::Decoder::new(rate, f, p);
                    d.process(iq);
                    (off, score::normalize(&d.text()))
                }).collect::<Vec<_>>()
            })
        }).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    for ((i, f, db), (a, b)) in jobs.iter().zip(&res) {
        writeln!(index, "sig{i:03}\t{name}\t{f:.0}\t{db:.1}\t{a}\t{b}").unwrap();
    }
    println!("{} signals", jobs.len());
}

/// The soft decoder's text on one signal of a capture, cut into windows of `win_s`
/// seconds by when it was decoded (the final text split at the lengths it had at each
/// window's end), with the language model off and on. One line per window and setting:
/// `start_s \t lm \t text`. nndata timed <capture.iq> <rate> <freq Hz> <win s>
fn timed(path: &str, rate: u32, freq: f64, win_s: f64) {
    let bytes = std::fs::read(path).unwrap();
    let iq: Vec<C32> = bytes.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    let step = (win_s * rate as f64) as usize;
    let bb = baseband(&iq, rate, freq);
    write_c32(&mut std::io::BufWriter::new(std::fs::File::create(format!("{path}.{freq:.0}.c32")).unwrap()), &bb);
    for (lm, key) in [(0.0f32, 2usize), (0.3, 4)] {
        let mut p = cwdecode::soft::Params::default();
        p.lm = lm;
        p.lm_key = key;
        let mut d = cwdecode::decoder::Decoder::new(rate, freq, p);
        let mut lens = Vec::new();
        for chunk in iq.chunks(step) {
            d.process(chunk);
            lens.push(d.text().chars().count());
        }
        let fin: Vec<char> = d.text().chars().collect();
        let mut a = 0;
        for (i, &l) in lens.iter().enumerate() {
            let b = l.min(fin.len()).max(a);
            let t: String = fin[a..b].iter().collect();
            println!("{:.0}\t{lm}\t{}", i as f64 * win_s, t.trim());
            a = b;
        }
    }
}

/// A capture with white noise added, so real keying (fists, fading, clicks) can be tested
/// at lower SNR with a known text. Raises the noise floor by `extra_db`; writes the
/// result as <out>.iq (same format). nndata degrade <capture.iq> <rate> <extra dB> <out.iq> [seed]
fn degrade(path: &str, rate: u32, extra_db: f32, out: &str, seed: u64) {
    let bytes = std::fs::read(path).unwrap();
    let mut iq: Vec<C32> = bytes.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    let size = 4096;
    let mut sp = Spectrum::new(size, rate);
    sp.push(&iq[..iq.len().min(rate as usize * 60)], 0.0);
    let mut v = sp.power.clone();
    v.sort_by(|a, b| a.total_cmp(b));
    // Median of an exponential = ln 2 x mean; Hann window sum of squares = 0.375 N.
    let v0 = v[v.len() / 2] / std::f32::consts::LN_2 / (size as f32 * 0.375);
    let add = v0 * (10f32.powf(extra_db / 10.0) - 1.0);
    let sd = (add / 2.0).sqrt();
    let mut rng = Rng::new(seed);
    for s in iq.iter_mut() {
        let u1 = rng.uniform().max(1e-12);
        let u2 = rng.uniform();
        let r = (-2.0 * u1.ln()).sqrt() as f32 * sd;
        let th = (2.0 * std::f64::consts::PI * u2) as f32;
        *s += C32::new(r * th.cos(), r * th.sin());
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
    write_c32(&mut f, &iq);
    println!("noise floor raised {extra_db} dB (added variance {add:.3e} over {v0:.3e})");
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("synth") => synth(&a[2], a[3].parse().unwrap(), a[4].parse().unwrap()),
        Some("scan") => scan(&a[2], a[3].parse().unwrap(), &a[4], a.get(5).and_then(|v| v.parse().ok()).unwrap_or(12.0)),
        Some("timed") => timed(&a[2], a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap()),
        Some("degrade") => degrade(&a[2], a[3].parse().unwrap(), a[4].parse().unwrap(), &a[5], a.get(6).and_then(|v| v.parse().ok()).unwrap_or(5)),
        Some("bench") => bench(&a[2]),
        Some("llr") => llr(&a[2], a[3].parse().unwrap(), &a[4]),
        Some("gapbench") => gapbench(&a[2], &a[3]),
        Some("real") => real(&a[2], a.get(3).map(|s| s.as_str()).unwrap_or("/private/tmp/sdrainer/pipeline/testdata")),
        _ => eprintln!("nndata synth <dir> <clips> <seed> | real <dir> [recordings]"),
    }
}

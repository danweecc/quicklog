//! The live decoder (`Decoder`, as the app runs it, 0.5 s chunks) in each reading mode,
//! on recorded 1 kHz basebands:
//!
//!   live <cwml dir> <lexicon file> [hand]
//!
//! real: the 93 real signals (data/real, characters wrong per character sent); junk:
//! characters per minute on channels with no CW (data/cap1) and on steady carriers (cap5);
//! HS0EDP: the hand-sent passage (cap8). Also the CPU time per mode.
use cwdecode::decoder::{Decoder, Mode};
use cwdecode::dsp::C32;
use cwdecode::lexicon::Lexicon;
use cwdecode::score;
use std::path::Path;
use std::sync::Arc;

fn load(p: &Path) -> Vec<C32> {
    std::fs::read(p).unwrap().chunks_exact(8).map(|c| C32::new(f32::from_le_bytes(c[..4].try_into().unwrap()), f32::from_le_bytes(c[4..].try_into().unwrap()))).collect()
}

fn run(x: &[C32], mode: Mode, lex: &Option<Arc<Lexicon>>, hand: bool) -> String {
    let mut d = Decoder::new(1000, 0.0, Default::default());
    d.set_lexicon(lex.clone());
    d.set_hand_sent(hand);
    d.set_mode(mode);
    for c in x.chunks(500) {
        d.process(c);
    }
    d.finish();
    d.text_shown(usize::MAX).into_iter().map(|c| c.0).collect()
}

fn par<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let n = std::env::var("THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
    let items: Vec<(usize, T)> = items.into_iter().enumerate().collect();
    let mut buckets: Vec<Vec<(usize, T)>> = (0..n).map(|_| Vec::new()).collect();
    for (k, it) in items {
        buckets[k % n].push((k, it));
    }
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let hs: Vec<_> = buckets.into_iter().map(|b| s.spawn(|| b.into_iter().map(|(k, it)| (k, f(it))).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let w = Path::new(&a[1]);
    let lex = if a.get(2).is_some_and(|s| s != "-") { Some(Arc::new(Lexicon::from_file(Path::new(&a[2])).unwrap())) } else { None };
    let hand = a.get(3).is_some_and(|s| s == "hand");
    if let Ok(one) = std::env::var("ONE") {
        let x = load(&if one.contains('/') { w.join(&one) } else { w.join(format!("data/real/{one}.c32")) });
        for mode in [Mode::Classic, Mode::Neural, Mode::Fused] {
            let t0 = std::time::Instant::now();
            let t = run(&x, mode, &lex, hand);
            if mode == Mode::Neural && std::env::var("SHOWQ").is_ok() {
                let mut d = Decoder::new(1000, 0.0, Default::default());
                d.set_lexicon(lex.clone());
                d.set_mode(mode);
                for c in x.chunks(500) {
                    d.process(c);
                }
                d.finish();
                println!("{}", d.text_shown(usize::MAX).iter().map(|(c, s)| format!("{c}{:.0}", s.q * 20.0)).collect::<Vec<_>>().join(" "));
            }
            println!("{mode:?} {:.2} s for {:.1} s: {t}", t0.elapsed().as_secs_f64(), x.len() as f64 / 1000.0);
        }
        return;
    }
    let real: Vec<(Vec<C32>, Vec<String>)> = std::fs::read_to_string(w.join("data/real/index.txt"))
        .unwrap()
        .lines()
        .map(|l| {
            let v: Vec<&str> = l.split('\t').collect();
            (load(&w.join(format!("data/real/{}.c32", v[0]))), v[3].split('|').map(score::normalize).collect())
        })
        .collect();
    let junk: Vec<Vec<C32>> = std::fs::read_to_string(w.join("data/cap1/index.txt"))
        .map(|t| {
            t.lines()
                .filter_map(|l| {
                    let v: Vec<&str> = l.split('\t').collect();
                    (v.len() > 5 && v[4].is_empty() && v[5].is_empty()).then(|| load(&w.join(format!("data/cap1/{}.c32", v[0]))))
                })
                .collect()
        })
        .unwrap_or_default();
    let carriers: Vec<Vec<C32>> = [-17186, -729, 2821, 7942].iter().map(|o| load(&w.join(format!("cap5/c5.iq.{o}.c32")))).collect();
    let hs = load(&w.join("cap8/c8.iq.-2997.c32"));
    let want = "hs8lhv de hs0edp ge ge ur rst 599 5nn op op chalong chalong";
    let modes: Vec<Mode> = match std::env::var("MODES").as_deref() {
        Ok("fused") => vec![Mode::Fused],
        _ => vec![Mode::Classic, Mode::Neural, Mode::Fused],
    };
    for mode in modes {
        let t0 = std::time::Instant::now();
        let outs = par(real.iter().collect(), |(x, _)| run(x, mode, &lex, hand));
        let cpu = t0.elapsed().as_secs_f64();
        let (mut e, mut n) = (0, 0);
        for ((_, overs), t) in real.iter().zip(&outs) {
            let (a, b) = score::overs_error(overs, t);
            e += a;
            n += b;
        }
        let secs: f64 = real.iter().map(|r| r.0.len() as f64 / 1000.0).sum();
        let jc: Vec<usize> = par(junk.iter().collect(), |x| run(x, mode, &lex, hand).chars().filter(|c| *c != ' ').count());
        let jmin: f64 = junk.iter().map(|x| x.len() as f64 / 60000.0).sum();
        let cc: Vec<usize> = par(carriers.iter().collect(), |x| run(x, mode, &lex, hand).chars().filter(|c| *c != ' ').count());
        let cmin: f64 = carriers.iter().map(|x| x.len() as f64 / 60000.0).sum();
        let h = run(&hs, mode, &lex, hand);
        let hc: Vec<char> = h.chars().collect();
        let best = (0..hc.len().max(1))
            .step_by(3)
            .map(|i| {
                let s: String = hc[i.min(hc.len())..(i + want.len() + 15).min(hc.len())].iter().collect();
                (score::best_match_distance(want, &s), s)
            })
            .min()
            .unwrap_or((want.len(), String::new()));
        println!(
            "{mode:?}{}: real {:.4} | junk {:.1}/min | carriers {:.1}/min | HS0EDP {:.2} {:?} | {:.0}x real time on {} threads",
            if hand { " (hand-sent)" } else { "" },
            e as f64 / n as f64,
            jc.iter().sum::<usize>() as f64 / jmin.max(1e-9),
            cc.iter().sum::<usize>() as f64 / cmin,
            best.0 as f64 / want.len() as f64,
            best.1,
            secs / cpu,
            std::thread::available_parallelism().map_or(0, |n| n.get())
        );
    }
}

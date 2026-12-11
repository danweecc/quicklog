//! Lost-element guessing: synthetic CW with elements lost in fades, decoded with the guess
//! off and on. Clean signals too, where every guess shown is a wrong change.
//!
//! cargo run --release -p cwdecode --example lost -- [prior] [lost_ev]
use cwdecode::decoder::Decoder;
use cwdecode::gen::{self, Rng, Signal};
use cwdecode::score;
use cwdecode::soft::Params;

fn run(text: &str, wpm: f64, snr: f64, drop: f64, amp: (f64, f64), seed: u64, lost: f32, lost_ev: f32) -> (String, usize) {
    let mut s = Signal::new(text, wpm, 300.0);
    s.fist.jitter = 0.08;
    s.fist.drift = 0.1;
    s.drop = drop;
    s.drop_amp = amp;
    let iq = gen::render(&[s], 8000, snr, seed);
    let mut p = Params::default();
    p.lost = lost;
    p.lost_ev = lost_ev;
    p.lost_min = std::env::var("LOST_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(p.lost_min);
    let mut d = Decoder::new(8000, 300.0, p);
    d.process(&iq);
    let shown = d.text_shown(usize::MAX);
    let kept = cwdecode::present::lost_elements(&shown, &|_| false);
    let guesses = kept.iter().filter(|c| c.1.guess).count();
    if std::env::var("RAW").is_ok() {
        let raw: String = shown.iter().map(|c| if c.1.alt.is_some() { c.0.to_ascii_uppercase() } else { c.0 }).collect();
        println!("    raw  {raw}");
    }
    (kept.iter().map(|c| c.0).collect(), guesses)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let prior: f32 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(cwdecode::soft::LOST_PRIOR);
    let lost_ev: f32 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.5);
    let seeds: u64 = std::env::var("SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
    let verbose = std::env::var("VERBOSE").is_ok();
    println!("prior {prior}  lost_ev {lost_ev}");
    println!("{:>24} {:>5}  {:>8} {:>8}  {:>7}", "case", "SNR", "CER off", "CER on", "guesses");
    let cases: [(&str, f64, (f64, f64)); 4] = [("clean", 0.0, (0.0, 0.0)), ("lost 8% gone", 0.08, (0.0, 0.0)), ("lost 8% faded 20-40%", 0.08, (0.2, 0.4)), ("traps MT GT NT AT", 0.0, (0.0, 0.0))];
    let only = std::env::var("CASE").ok();
    let snrs: Vec<f64> = std::env::var("SNRS").map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or(vec![14.0, 8.0, 4.0]);
    for (name, drop, amp) in cases {
        if only.as_ref().is_some_and(|o| !name.contains(o.as_str())) {
            continue;
        }
        for &snr in &snrs {
            let (mut eoff, mut eon, mut n, mut g) = (0, 0, 0, 0);
            for &wpm in &[18.0, 26.0] {
                for seed in 0..seeds {
                    let mut rng = Rng::new(seed * 1000 + wpm as u64 + 17);
                    let text = if name.starts_with("traps") { "cq cq de mt gt nt at amt gtx ntr cq cq k".to_string() } else { gen::ham_text(&mut rng, 12) };
                    let (off, _) = run(&text, wpm, snr, drop, amp, seed + 7, f32::NEG_INFINITY, lost_ev);
                    let (on, guesses) = run(&text, wpm, snr, drop, amp, seed + 7, prior, lost_ev);
                    let t = score::normalize(&text);
                    eoff += score::best_match_distance(&t, &score::normalize(&off));
                    eon += score::best_match_distance(&t, &score::normalize(&on));
                    n += t.chars().count();
                    g += guesses;
                    if verbose && off != on {
                        println!("    sent {t}\n    off  {}\n    on   {}", score::normalize(&off), score::normalize(&on));
                    }
                }
            }
            println!("{:>24} {:>5.0}  {:>8.3} {:>8.3}  {:>7}", name, snr, eoff as f32 / n as f32, eon as f32 / n as f32, g);
        }
    }
}

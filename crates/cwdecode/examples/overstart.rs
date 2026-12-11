//! The start of the other station's over, just after ours: "r 9v1zv de jf3bfs k" some time
//! after our sending ends (the TX marking active while we send). How often do the R and
//! the first letters come out?
//!
//! cargo run --release -p cwdecode --example overstart [-- no-tx]
use cwdecode::decoder::Decoder;
use cwdecode::gen::{self, Signal};

fn main() {
    let no_tx = std::env::args().any(|a| a == "no-tx");
    // Their CQ first, then our sending 20 dB louder than them (as a TX monitor may be).
    let loud = std::env::args().any(|a| a == "loud");
    // Our sending 20 dB louder, with nothing heard from them before (they answer our CQ).
    let loud_only = std::env::args().any(|a| a == "loud-only");
    let verbose = std::env::var("VERBOSE").is_ok();
    let seeds: u64 = std::env::var("SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
    let rate = 12000;
    let only: Option<Vec<f64>> = std::env::var("CASE").ok().map(|v| v.split(',').map(|x| x.parse().unwrap()).collect());
    println!("{:>5} {:>4} {:>5}   {:>9} {:>9} {:>9} {:>9}", "SNR", "wpm", "gap", "R shown", "R raw", "r9v1 shown", "call shown");
    let snrs: Vec<f64> = std::env::var("SNRS").map_or(vec![20.0, 10.0, 6.0, 3.0], |v| v.split(',').map(|x| x.parse().unwrap()).collect());
    for snr in snrs {
        for wpm in [18.0, 26.0] {
            let gaps: Vec<f64> = std::env::var("GAPS").map_or(vec![0.1, 0.3, 1.0, 3.0, 10.0], |v| v.split(',').map(|x| x.parse().unwrap()).collect());
            for gap in gaps {
                if only.as_ref().is_some_and(|o| o[..] != [snr, wpm, gap]) {
                    continue;
                }
                let (mut r_shown, mut r_raw, mut head, mut call, mut n) = (0, 0, 0, 0, 0);
                for seed in 0..seeds {
                    let mut ours = Signal::new(if no_tx { "" } else { "jf3bfs de 9v1zv 5nn tu k" }, 24.0, 300.0);
                    ours.start_s = 0.5;
                    let mut cq = Signal::new("cq cq de jf3bfs k", wpm, 300.0);
                    cq.start_s = 0.5;
                    if loud {
                        let (_, cq_end) = gen::keying(&cq.text, &cq.fist, cq.start_s, &mut gen::Rng::new(1));
                        ours.start_s = cq_end + 1.0;
                        ours.amp = 10.0;
                    }
                    let (keyed, end) = gen::keying(&ours.text, &ours.fist, ours.start_s, &mut gen::Rng::new(1));
                    let tx_end = keyed.last().map_or(end, |k| k.1 + 0.01);
                    let mut theirs = Signal::new("r 9v1zv de jf3bfs k", wpm, 300.0);
                    theirs.fist.jitter = 0.08;
                    theirs.start_s = tx_end + gap;
                    if loud_only {
                        ours.amp = 10.0;
                    }
                    let tx_start = ours.start_s - 0.1;
                    let mut signals = vec![ours, theirs];
                    if loud {
                        signals.push(cq);
                    }
                    let iq = gen::render(&signals, rate, snr, 7 + seed);
                    let mut d = Decoder::new(rate, 300.0, Default::default());
                    for (k, chunk) in iq.chunks(512).enumerate() {
                        let arrived = ((k + 1) * 512) as f64 / rate as f64;
                        d.set_tx(!no_tx && (tx_start..tx_end).contains(&arrived));
                        d.process(chunk);
                        if std::env::var("TRACE").is_ok() && arrived > tx_end - 0.3 && arrived < tx_end + gap + 1.5 {
                            let (sg, mk, o, key) = d.trace();
                            println!("      {:.2} {} sigma {:.3} mark {:.3} out {:.3} key {} filt {} wpm {:.0}", arrived, if arrived < tx_end { "TX" } else { "  " }, sg, mk, o, key as u8, d.filter_ms(), d.wpm());
                        }
                    }
                    let v = d.text_shown(usize::MAX);
                    let after = v.iter().rposition(|c| c.1.tx).map_or(0, |i| i + 1);
                    let theirs_txt: String = v[after..].iter().map(|c| c.0).collect();
                    let compact: String = theirs_txt.chars().filter(|c| *c != ' ').collect();
                    let raw: String = d.raw_text().chars().filter(|c| *c != ' ').collect();
                    // Their part of the raw text: after our "tuk" (if any).
                    let raw_theirs = raw.rsplit_once("tuk").map_or(raw.as_str(), |r| r.1).to_string();
                    r_shown += compact.starts_with('r') as usize;
                    r_raw += raw_theirs.starts_with('r') as usize;
                    head += compact.starts_with("r9v1") as usize;
                    call += compact.contains("9v1zv") as usize;
                    n += 1;
                    if verbose {
                        println!("    shown {:?}\n    raw   {:?}", v.iter().map(|c| if c.1.tx { c.0.to_ascii_uppercase() } else { c.0 }).collect::<String>(), d.raw_text());
                    }
                }
                println!("{:>5.0} {:>4.0} {:>5.1}   {:>6}/{n} {:>6}/{n} {:>6}/{n} {:>6}/{n}", snr, wpm, gap, r_shown, r_raw, head, call);
            }
        }
    }
}

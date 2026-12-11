//! A recorded signal: its SNR, and the decode with lost-element guessing off and on.
//!
//! capture <file.iq> <rate> <offset Hz from the DDS> [search span Hz]
use cwdecode::decoder::Decoder;
use cwdecode::dsp::C32;
use cwdecode::spectrum::Spectrum;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rate: u32 = a[2].parse().unwrap();
    let off: f32 = a[3].parse().unwrap();
    let span: f32 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(150.0);
    let b = std::fs::read(&a[1]).unwrap();
    let iq: Vec<C32> = b.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    let mut sp = Spectrum::new(16384 * rate as usize / 48000, rate);
    sp.push(&iq, 0.0);
    let peak = sp.peak_near(off, span);
    let lo = sp.bin_of(off - 1000.0);
    let hi = sp.bin_of(off + 1000.0);
    let mut v: Vec<f32> = sp.power[lo.min(hi)..lo.max(hi)].to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let floor = v[v.len() / 2];
    let p = sp.power[sp.bin_of(peak)];
    let n0 = floor / sp.bin_hz(); // noise per Hz
    // Keyed about 45% of the time: the carrier is the average over that.
    let carrier = ((p - floor) / 0.45).max(1e-12);
    println!("{}: {:.0} s, signal at {:+.1} Hz, {:.1} dB above the noise in a {:.1} Hz bin", a[1], iq.len() as f32 / rate as f32, peak, 10.0 * (p / floor).log10(), sp.bin_hz());
    println!("  carrier SNR in 500 Hz: {:.1} dB", 10.0 * (carrier / (n0 * 500.0)).log10());
    for (name, guess) in [("off", false), ("on", true)] {
        let mut params = cwdecode::soft::Params::default();
        if let Some(v) = std::env::var("LOST_MIN").ok().and_then(|v| v.parse().ok()) {
            params.lost_min = v;
        }
        let mut d = Decoder::new(rate, peak as f64, params);
        d.set_guess(guess);
        let mut snrs = Vec::new();
        let mut wpm = Vec::new();
        for chunk in iq.chunks(rate as usize / 10) {
            d.process(chunk);
            if d.signal() {
                snrs.push(d.snr_db());
                wpm.push(d.wpm());
            }
        }
        snrs.sort_by(|a, b| a.total_cmp(b));
        wpm.sort_by(|a, b| a.total_cmp(b));
        let med = |v: &[f32]| v.get(v.len() / 2).copied().unwrap_or(f32::NAN);
        if !guess {
            let wpm = med(&wpm);
            let bw = wpm / 1.2;
            println!("  signal present {:.0}% of the time; decoder mark SNR median {:.1} dB; {:.0} wpm (matched filter ~{:.0} Hz: carrier SNR there {:.1} dB)", 100.0 * snrs.len() as f32 / (iq.len() as f32 / rate as f32 * 10.0), med(&snrs), wpm, bw, 10.0 * (carrier / (n0 * bw)).log10());
            println!("  raw (no squelch): {}", d.raw_text());
        }
        let shown = d.text_shown(usize::MAX);
        let raw: String = shown.iter().map(|c| if c.1.alt.is_some() { c.0.to_ascii_uppercase() } else { c.0 }).collect();
        println!("  guess {name}: {}", d.text());
        if guess {
            println!("  guesses before the word check (upper case): {raw}");
        } else {
            let line = cwdecode::present::lost_elements(&shown, &|_| false);
            let line = cwdecode::words::split_words(&line, &|_| false);
            let calls = cwdecode::context::repeated_calls(&[line.clone()]);
            let (fixed, raws) = cwdecode::context::correct(&line, &calls, &|_| false);
            println!("  spaced:    {}", line.iter().map(|c| c.0).collect::<String>());
            println!("  corrected: {}", fixed.iter().map(|c| if c.1.guess { c.0.to_ascii_uppercase() } else { c.0 }).collect::<String>());
            println!("  {} words corrected: {}", raws.len(), raws.iter().map(|r| format!("{}→{}", r.2, fixed[r.0..r.1].iter().map(|c| c.0).collect::<String>())).collect::<Vec<_>>().join(" "));
        }
    }
}

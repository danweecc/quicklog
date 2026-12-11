// Find CW signals in an I/Q file and decode each: skim <file> <rate> <center Hz> [min dB]
use cwdecode::decoder::Decoder;
use cwdecode::dsp::C32;
use cwdecode::spectrum::Spectrum;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rate: u32 = a[2].parse().unwrap();
    let center: f64 = a[3].parse().unwrap();
    let min_db: f32 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(8.0);
    let b = std::fs::read(&a[1]).unwrap();
    let iq: Vec<C32> = b.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    // 2048-point frames at 48 kHz = 23 Hz bins; scale with rate.
    let size = (8192 * rate / 48000) as usize;
    let mut sp = Spectrum::new(size, rate);
    sp.push(&iq, 0.0);
    // Peak-hold of short frames finds keyed signals better than the average; use average with noise median.
    let mut v = sp.power.clone();
    v.sort_by(|a, b| a.total_cmp(b));
    let med = v[v.len() / 2];
    let edge = (size as f32 * 0.04) as usize;
    let mut peaks = Vec::new();
    for k in edge..size - edge {
        let db = 10.0 * (sp.power[k] / med).log10();
        let w = 6;
        if db >= min_db && (k - w..=k + w).all(|j| sp.power[j] <= sp.power[k]) {
            peaks.push((sp.freq_of(k), db));
        }
    }
    println!("{} s, {} peaks >= {min_db} dB over the median", iq.len() as u32 / rate, peaks.len());
    for (f, db) in peaks {
        let f = sp.peak_near(f, 10.0) as f64;
        let mut d = Decoder::new(rate, f, Default::default());
        d.process(&iq);
        println!("{:>10.2} kHz {:>5.1} dB  {:>3.0} wpm  {}", (center + f) / 1000.0, db, d.wpm(), d.text().trim());
    }
}

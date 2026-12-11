//! Write a test-card SSTV signal as a WAV file:
//! `cargo run -p sstv --example sstvgen -- S1 out.wav [offset_hz] [clock_ppm]`

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: sstvgen MODE out.wav [offset_hz] [clock_ppm]");
        std::process::exit(2);
    }
    let mode = sstv::modes::by_name(&a[1]).expect("unknown mode");
    let opt = sstv::encode::Options {
        offset_hz: a.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0),
        clock_ppm: a.get(4).and_then(|s| s.parse().ok()).unwrap_or(0.0),
        lead_s: 0.5,
    };
    let audio: Vec<f32> = sstv::encode::encode(&sstv::testcard::testcard(mode), 12000, &opt).into_iter().map(|s| s * 0.5).collect();
    std::fs::write(&a[2], sstv::wav::write(12000, &audio)).unwrap();
}

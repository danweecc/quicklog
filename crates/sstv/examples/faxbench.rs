//! WeFax bench: a generated chart (−80 ppm clock) decoded at several SNRs (2500 Hz): rows, slant, phasing.
use sstv::wefax::{encode, FaxDecoder, FaxEvent, FaxOptions};
fn main() {
    let rate = 12000u32;
    let rows: Vec<Vec<u8>> = (0..200).map(|y| (0..1810).map(|x| if x % 100 < 6 || (x + y * 3) % 500 < 5 { 0 } else { 255 }).collect()).collect();
    let mut a = vec![0.0f32; rate as usize * 3];
    a.extend(encode(&rows, rate, &FaxOptions { clock_ppm: -80.0, ..Default::default() }));
    a.extend(vec![0.0; rate as usize * 3]);
    let mut seed = 0x12345u64;
    for snr in [20.0f64, 10.0, 5.0, 0.0, -3.0, -6.0] {
        let sigma = (0.125 / 10f64.powf(snr / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt();
        let noisy: Vec<f32> = a.iter().map(|&x| {
            seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
            let u = ((seed >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
            seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
            let v = (seed >> 11) as f64 / (1u64 << 53) as f64;
            x + (sigma * (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
        }).collect();
        let mut d = FaxDecoder::for_audio(rate);
        let mut log = String::new();
        for c in noisy.chunks(4096) {
            for e in d.feed_audio(c) {
                match e {
                    FaxEvent::Started { mode, phased } => log += &format!(" start {} phased {phased};", mode.short),
                    FaxEvent::Finished(p, _) => log += &format!(" done {} rows {:+.0} ppm;", p.rows, p.clock_ppm),
                    _ => {}
                }
            }
        }
        if let Some((p, _)) = d.finish() {
            log += &format!(" (cut) {} rows {:+.0} ppm", p.rows, p.clock_ppm);
        }
        println!("{snr:5.0} dB:{log}");
    }
}

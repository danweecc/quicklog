// CPU cost on a real capture: cpu <file> <rate> <signal offset Hz>
use cwdecode::decoder::Decoder;
use cwdecode::dsp::C32;
use cwdecode::spectrum::Spectrum;
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rate: u32 = a[2].parse().unwrap();
    let off: f64 = a[3].parse().unwrap();
    let b = std::fs::read(&a[1]).unwrap();
    let iq: Vec<C32> = b.chunks_exact(8).map(|b| C32::new(f32::from_le_bytes(b[0..4].try_into().unwrap()), f32::from_le_bytes(b[4..8].try_into().unwrap()))).collect();
    let secs = iq.len() as f64 / rate as f64;
    let size = ((rate / 12) as usize).next_power_of_two();
    let t = Instant::now();
    let (mut f, mut s) = (Spectrum::new(size, rate), Spectrum::new(size, rate));
    for c in iq.chunks(2048) {
        f.push(c, 0.35);
        s.push(c, 0.04);
    }
    let sp = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let mut d = Decoder::new(rate, off, Default::default());
    for c in iq.chunks(2048) {
        d.process(c);
    }
    let de = t.elapsed().as_secs_f64();
    println!("{rate} Hz, {secs:.0} s of I/Q: spectrum {:.2}% of one core, decoder {:.2}% of one core", 100.0 * sp / secs, 100.0 * de / secs);
}

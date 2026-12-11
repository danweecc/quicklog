//! One noisy test card through the live decoder, printing every event:
//! `weakone MODE SNR`
use sstv::encode::{encode, Options};
use sstv::{Decoder, Event};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m = sstv::modes::by_name(&a[1]).unwrap();
    let snr: f32 = a[2].parse().unwrap();
    let rate = 12000u32;
    let card = sstv::testcard::testcard(m);
    let mut x = vec![0.0f32; 2 * rate as usize];
    x.extend(encode(&card, rate, &Options { offset_hz: 30.0, clock_ppm: 200.0, lead_s: 0.0 }));
    x.extend(vec![0.0; 2 * rate as usize]);
    let p_sig = 0.5f64;
    let sigma = (p_sig / 10f64.powf(snr as f64 / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt() as f32;
    let mut s = 0x9e3779b97f4a7c15u64 ^ snr.to_bits() as u64;
    let mut g = || {
        let mut n = || { s ^= s << 13; s ^= s >> 7; s ^= s << 17; (s >> 11) as f64 / (1u64 << 53) as f64 };
        let (u, v) = (n().max(1e-12), n());
        ((-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
    };
    for v in x.iter_mut() {
        *v += sigma * g();
    }
    let mut d = Decoder::new(rate);
    let mut pos = 0usize;
    for c in x.chunks(2048) {
        pos += c.len();
        for e in d.feed(c) {
            let t = pos as f64 / rate as f64;
            match e {
                Event::Started { mode, offset_hz } => println!("{t:7.2}s start {} {offset_hz:+.1} Hz", mode.name),
                Event::Finished(p) => println!("{t:7.2}s done {} rows {}/{} cut {} sync {:.0}% clock {:+.0}", p.mode.name, p.rows, p.height, p.cut_short, p.sync_ok * 100.0, p.clock_ppm),
                _ => {}
            }
        }
    }
}

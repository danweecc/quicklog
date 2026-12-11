use cwdecode::decoder::Decoder;
use cwdecode::gen::{self, Signal};
use std::time::Instant;
fn main() {
    for rate in [48000u32, 96000, 192000, 384000, 768000] {
        let s = Signal::new("cq cq de 9v1zv 9v1zv k", 25.0, 1200.0);
        let iq = gen::render(&[s], rate, 6.0, 1);
        let secs = iq.len() as f32 / rate as f32;
        let t = Instant::now();
        let mut d = Decoder::new(rate, 1200.0, Default::default());
        d.process(&iq);
        let e = t.elapsed().as_secs_f32();
        println!("{rate:>6} Hz: {:.1}% of one core  text {:?}  wpm {:.0}", 100.0 * e / secs, d.text().trim(), d.wpm());
    }
}

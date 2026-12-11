//! Header-less detection over a short window: the score [`Recorder::decode`] gives the
//! last `AUTO_S` seconds of (a) noise alone, (b) a picture with its header cut off at
//! several SNRs, (c) a picture's content with the sync pulses replaced by black.
//! `autobench [window_s]`

use sstv::encode::{encode, Options};
use sstv::record::Recorder;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f32 {
        let (u, v) = (self.next().max(1e-12), self.next());
        ((-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
    }
}

fn score(a: &[f32], rate: u32) -> (f32, String) {
    let mut r = Recorder::new(rate);
    r.feed(a);
    match r.decode(None) {
        Some((p, _, f)) => (f.score, p.mode.short.to_string()),
        None => (0.0, "-".into()),
    }
}

fn main() {
    let win: f64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(25.0);
    let rate = 12000u32;
    let n = (win * rate as f64) as usize;
    let sig = |snr: f32| (0.125 / 10f64.powf(snr as f64 / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt() as f32;
    let mut rng = Rng(12345);
    let mut noise_scores: Vec<f32> = (0..40).map(|_| score(&(0..n).map(|_| rng.gauss() * 0.3).collect::<Vec<_>>(), rate).0).collect();
    noise_scores.sort_by(f32::total_cmp);
    println!("noise alone, {win} s: max {:.3}  95% {:.3}", noise_scores[39], noise_scores[37]);
    let img = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(std::env::var("AUTO_PIC").unwrap()).unwrap()));
    let mut r = img.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    r.next_frame(&mut buf).unwrap();
    for m in ["S1", "M1", "R36", "PD120", "S2", "M2"] {
        let mode = sstv::modes::by_name(m).unwrap();
        let mut pic = sstv::Picture::new(mode);
        for y in 0..mode.height {
            for x in 0..mode.width {
                let (sy, sx) = (y * 256 / mode.height, x * 320 / mode.width);
                for k in 0..3 {
                    pic.px[(y * mode.width + x) * 3 + k] = buf[(sy * 320 + sx) * 3 + k];
                }
            }
        }
        let a: Vec<f32> = encode(&pic, rate, &Options { offset_hz: 40.0, clock_ppm: 150.0, lead_s: 0.0 }).into_iter().map(|s| s * 0.5).collect();
        // A window from the middle of the picture (no header).
        let mid = a.len() / 3;
        let seg = &a[mid..(mid + n).min(a.len())];
        let mut line = format!("{m:6}");
        for snr in [6.0f32, 0.0, -4.0, -8.0, -10.0] {
            let s = sig(snr);
            let x: Vec<f32> = seg.iter().map(|&v| v + s * rng.gauss()).collect();
            let (sc, got) = score(&x, rate);
            line += &format!("  {snr:+3.0} dB {sc:.3} {got:5}");
        }
        println!("{line}");
    }
}

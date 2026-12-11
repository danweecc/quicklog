//! Receive without a header: record, then find mode, timing and mistuning after the fact.
//! `cargo test -p sstv --release --test record -- --nocapture` prints what was found;
//! SSTV_PNG=dir also writes the pictures.

use sstv::encode::{encode, Options};
use sstv::modes::by_name;
use sstv::record::Recorder;
use sstv::testcard::testcard;
use sstv::Picture;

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

/// A picture with its header cut off, 3 s of nothing either side, noise for this SNR in
/// 2500 Hz (None: no noise).
fn signal(mode: &str, rate: u32, offset_hz: f32, clock_ppm: f64, snr_db: Option<f32>, cut_s: f64) -> (Picture, Vec<f32>) {
    let m = by_name(mode).unwrap();
    let card = testcard(m);
    let mut pic = encode(&card, rate, &Options { offset_hz, clock_ppm, lead_s: 0.0 });
    let cut = ((0.91 + m.preamble_s() + cut_s) * rate as f64) as usize;
    pic.drain(..cut);
    let pad = vec![0.0f32; 3 * rate as usize];
    let mut x: Vec<f32> = pad.iter().chain(&pic).chain(&pad).copied().collect();
    let sigma = match snr_db {
        Some(s) => (0.5 / 10f32.powf(s / 10.0) * (rate as f32 / 2.0) / 2500.0).sqrt(),
        None => 0.0,
    };
    let mut r = Rng(m.vis as u64 * 7919 + 3);
    for s in x.iter_mut() {
        *s = *s * 0.5 + 0.5 * sigma * r.gauss();
    }
    (card, x)
}

fn psnr(a: &Picture, b: &Picture) -> f32 {
    let rows = b.rows.min(a.height);
    let h = a.height as f32;
    let (mut se, mut n) = (0.0f64, 0usize);
    for y in 0..rows {
        let fy = y as f32 / h;
        if (0.47..0.88).contains(&fy) || (0.33..0.37).contains(&fy) {
            continue;
        }
        let r = y * a.width * 3..(y + 1) * a.width * 3;
        for (x, z) in a.px[r.clone()].iter().zip(&b.px[r]) {
            se += (*x as f64 - *z as f64).powi(2);
            n += 1;
        }
    }
    if n == 0 {
        return 0.0;
    }
    (10.0 * (255.0f64 * 255.0 / (se / n as f64).max(1e-9)).log10()) as f32
}

fn save(p: &Picture, name: &str) {
    let Ok(dir) = std::env::var("SSTV_PNG") else { return };
    let f = std::fs::File::create(format!("{dir}/{name}.png")).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), p.width as u32, p.height as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&p.px).unwrap();
}

fn run(mode: &str, offset_hz: f32, clock_ppm: f64, snr: Option<f32>) -> (bool, f32) {
    let rate = 12000;
    let (card, x) = signal(mode, rate, offset_hz, clock_ppm, snr, 0.0);
    let mut rec = Recorder::new(rate);
    for c in x.chunks(2048) {
        rec.feed(c);
    }
    let t = std::time::Instant::now();
    let got = rec.decode(None);
    let ms = t.elapsed().as_millis();
    match got {
        Some((p, _, f)) => {
            let q = psnr(&card, &p);
            println!(
                "{mode:6} {offset_hz:+5.0} Hz {clock_ppm:+6.0} ppm snr {:>5}: found {:6} score {:.2} offset {:+6.1} clock {:+6.0} rows {}/{} psnr {q:5.1} ({ms} ms)",
                snr.map(|s| format!("{s}")).unwrap_or("-".into()),
                f.mode.short,
                f.score,
                f.offset_hz,
                p.clock_ppm,
                p.rows,
                p.height
            );
            save(&p, &format!("rec_{mode}_{}", snr.unwrap_or(99.0)));
            (f.mode.short == by_name(mode).unwrap().short, q)
        }
        None => {
            println!("{mode:6} snr {snr:?}: nothing found ({ms} ms)");
            (false, 0.0)
        }
    }
}

#[test]
fn finds_mode_without_header() {
    for m in ["PD90", "SDX", "M1", "M2", "S1", "S2", "R36", "R72", "PD50", "PD90", "PD120", "PD160", "PD180", "PD240", "PD290"] {
        let (ok, q) = run(m, 70.0, 350.0, Some(20.0));
        assert!(ok, "{m}: wrong mode");
        assert!(q > 16.0, "{m}: psnr {q}");
    }
}

#[test]
fn weak_signal_without_header() {
    for m in ["M1", "S1", "R36", "PD120"] {
        let (ok, q) = run(m, -40.0, -250.0, Some(3.0));
        assert!(ok, "{m}: wrong mode");
        assert!(q > 7.0, "{m}: psnr {q}");
    }
}

/// Nothing to find in noise alone.
#[test]
fn noise_only() {
    let rate = 12000;
    let mut rec = Recorder::new(rate);
    let mut r = Rng(12345);
    let x: Vec<f32> = (0..rate * 60).map(|_| 0.3 * r.gauss()).collect();
    rec.feed(&x);
    let got = rec.decode(None);
    println!("noise: {:?}", got.as_ref().map(|g| (g.2.mode.short, g.2.score)));
    assert!(got.is_none_or(|g| g.2.score < 0.1));
}

#[test]
#[ignore]
fn sweep() {
    for m in ["M1", "S1", "R36", "PD120"] {
        for snr in [6.0, 3.0, 0.0, -2.0, -4.0, -6.0] {
            run(m, 30.0, 200.0, Some(snr));
        }
    }
}

/// Recording what a live decoder demodulated (as the app does) gives the same result.
#[test]
fn record_alongside_decoder() {
    let rate = 48000;
    let (_, x) = signal("S2", rate, 20.0, 100.0, Some(10.0), 0.0);
    let mut d = sstv::Decoder::new(rate);
    let mut rec = Recorder::new(rate);
    for c in x.chunks(2048) {
        d.feed(c);
        rec.push(d.last_steps(), d.last_z());
    }
    let (p, _, f) = rec.decode(None).expect("a picture");
    assert_eq!(f.mode.short, "S2");
    assert_eq!(p.rows, p.height);
    assert!((p.clock_ppm - 100.0).abs() < 20.0, "{} ppm", p.clock_ppm);
}

/// The audio a picture's recording is saved as decodes to the same picture.
#[test]
fn saved_recording_decodes_again() {
    let m = by_name("S1").unwrap();
    let card = testcard(m);
    let rate = 48000;
    let mut a = vec![0.0f32; rate as usize];
    a.extend(encode(&card, rate, &Options { offset_hz: 30.0, clock_ppm: 100.0, lead_s: 0.0 }).into_iter().map(|s| s * 0.5));
    a.extend(vec![0.0; rate as usize * 2]);
    let decode = |audio: &[f32], rate: u32| -> Option<Picture> {
        let mut d = sstv::Decoder::new(rate);
        let mut got = None;
        for c in audio.chunks(4096) {
            for e in d.feed(c) {
                if let sstv::Event::Finished(p) = e {
                    got = Some(p);
                }
            }
        }
        got
    };
    let first = decode(&a, rate).expect("decoded");
    let mut r = Recorder::new(rate);
    r.feed(&a);
    let (srate, saved) = r.audio(m.duration_s() + 5.0);
    assert_eq!(srate, 12000);
    let again = decode(&saved, srate).expect("decoded again");
    let se: f64 = first.px.iter().zip(&again.px).map(|(x, z)| (*x as f64 - *z as f64).powi(2)).sum();
    let psnr = 10.0 * (255.0f64 * 255.0 / (se / first.px.len() as f64)).log10();
    assert!(psnr > 30.0, "psnr {psnr:.1}");
}

//! Decode quality on synthetic signals: every mode clean, then mistuned, with a clock
//! error, and in noise. `cargo test -p sstv --release --test quality -- --nocapture`
//! prints the table; SSTV_PNG=dir also writes the decoded pictures.

use sstv::encode::{encode, Options};
use sstv::testcard::testcard;
use sstv::{Decoder, Event, Picture, MODES};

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

/// Add white noise for this SNR in a 2500 Hz bandwidth (the tone has power 0.5).
fn add_noise(x: &mut [f32], rate: u32, snr_db: f32, seed: u64) {
    let p_noise_2k5 = 0.5 / 10f32.powf(snr_db / 10.0);
    let sigma = (p_noise_2k5 * (rate as f32 / 2.0) / 2500.0).sqrt();
    let mut r = Rng(seed | 1);
    for s in x.iter_mut() {
        *s = *s * 0.5 + 0.5 * sigma * r.gauss();
    }
}

fn decode_all(audio: &[f32], rate: u32) -> Vec<Picture> {
    let mut d = Decoder::new(rate);
    let mut out = Vec::new();
    // Feed in TCI-sized blocks.
    for c in audio.chunks(2048) {
        for e in d.feed(c) {
            if let Event::Finished(p) = e {
                out.push(p);
            }
        }
    }
    // Let the last line through.
    for e in d.feed(&vec![0.0; rate as usize * 2]) {
        if let Event::Finished(p) = e {
            out.push(p);
        }
    }
    out.extend(d.abort());
    out
}

/// Over the bars, grey steps and ramp (the fine-line test areas are judged by eye: their
/// detail is beyond what the FM bandwidth carries, so any decoder scores low there).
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
    let mse = se / n as f64;
    (10.0 * (255.0f64 * 255.0 / mse.max(1e-9)).log10()) as f32
}

fn save(p: &Picture, name: &str) {
    let Ok(dir) = std::env::var("SSTV_PNG") else { return };
    let f = std::fs::File::create(format!("{dir}/{name}.png")).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), p.width as u32, p.height as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&p.px).unwrap();
}

struct Case {
    name: &'static str,
    opt: Options,
    snr: Option<f32>,
}

fn run(mode_names: &[&str], cases: &[Case], rate: u32) -> Vec<(String, String, f32, f32, f32)> {
    let mut rows = Vec::new();
    for m in MODES.iter().filter(|m| mode_names.is_empty() || mode_names.contains(&m.short)) {
        let card = testcard(m);
        for c in cases {
            let mut audio = encode(&card, rate, &c.opt);
            if let Some(snr) = c.snr {
                add_noise(&mut audio, rate, snr, m.vis as u64 * 7919 + 1);
            }
            let pics = decode_all(&audio, rate);
            let (q, ppm, off) = match pics.first() {
                Some(p) if p.mode.vis == m.vis => {
                    save(p, &format!("{}_{}", m.short, c.name));
                    (psnr(&card, p), p.clock_ppm, p.offset_hz)
                }
                _ => (0.0, 0.0, 0.0),
            };
            println!("{:6} {:12} psnr {:5.1} dB  clock {:7.0} ppm  offset {:6.1} Hz  pictures {}", m.short, c.name, q, ppm, off, pics.len());
            rows.push((m.short.to_string(), c.name.to_string(), q, ppm, off));
        }
    }
    rows
}

#[test]
fn every_mode_clean() {
    let rows = run(&[], &[Case { name: "clean", opt: Options { lead_s: 0.5, ..Default::default() }, snr: None }], 48000);
    for (m, _, q, ppm, _) in rows {
        assert!(q > 18.0, "{m}: {q} dB");
        assert!(ppm.abs() < 100.0, "{m}: {ppm} ppm");
    }
}

#[test]
fn impairments() {
    let cases = [
        Case { name: "mistuned+90", opt: Options { offset_hz: 90.0, lead_s: 0.5, ..Default::default() }, snr: None },
        Case { name: "mistuned-150", opt: Options { offset_hz: -150.0, lead_s: 0.5, ..Default::default() }, snr: None },
        Case { name: "clock+800", opt: Options { clock_ppm: 800.0, lead_s: 0.5, ..Default::default() }, snr: None },
        Case { name: "clock-2000", opt: Options { clock_ppm: -2000.0, lead_s: 0.5, ..Default::default() }, snr: None },
        Case { name: "snr15", opt: Options { lead_s: 0.5, ..Default::default() }, snr: Some(15.0) },
        Case { name: "snr6", opt: Options { lead_s: 0.5, clock_ppm: 300.0, ..Default::default() }, snr: Some(6.0) },
    ];
    let rows = run(&["M1", "S1", "R36", "PD120"], &cases, 48000);
    for (m, c, q, ppm, off) in rows {
        let min = match c.as_str() {
            "snr15" => 14.0,
            "snr6" => 8.0,
            _ => 17.0,
        };
        assert!(q > min, "{m} {c}: {q} dB");
        if c.starts_with("clock") {
            let want: f32 = c[5..].parse().unwrap();
            assert!((ppm - want).abs() < 60.0, "{m} {c}: {ppm} ppm");
        }
        if let Some(o) = c.strip_prefix("mistuned") {
            assert!((off - o.parse::<f32>().unwrap()).abs() < 5.0, "{m} {c}: {off} Hz");
        }
    }
}

/// How weak a signal still gives a picture (prints only; see the table).
#[test]
#[ignore]
fn noise_sweep() {
    let cases: Vec<Case> = [20.0, 10.0, 6.0, 3.0, 0.0, -3.0, -6.0]
        .iter()
        .map(|&s| Case { name: Box::leak(format!("snr{s}").into_boxed_str()), opt: Options { lead_s: 0.5, clock_ppm: 200.0, ..Default::default() }, snr: Some(s) })
        .collect();
    run(&["M1", "S1", "S2", "R36", "PD90", "PD120"], &cases, 48000);
}

/// Other audio rates TCI can deliver.
#[test]
fn audio_rates() {
    for rate in [8000, 12000, 24000] {
        let rows = run(&["S2"], &[Case { name: "clean", opt: Options { lead_s: 0.3, ..Default::default() }, snr: None }], rate);
        assert!(rows[0].2 > 20.0, "{rate}: {} dB", rows[0].2);
    }
}

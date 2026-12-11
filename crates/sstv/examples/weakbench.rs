//! Weak-signal bench: decode pictures with noise added and report PSNR against a clean
//! decode (or the test card), for the header path and the header-less (Start) path.
//!
//! `cargo run -p sstv --release --example weakbench -- [file.wav ...]`
//! With no files, test cards in a few modes. SNR is in 2500 Hz.
//! WEAK_SNR="6,3,0,-2,-4" picks the SNRs; WEAK_PNG=dir writes the noisy decodes.

use sstv::encode::{encode, Options};
use sstv::record::Recorder;
use sstv::testcard::testcard;
use sstv::{Decoder, Event, Picture};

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

fn psnr(a: &Picture, b: &Picture) -> f32 {
    if a.width != b.width || a.height != b.height {
        return 0.0;
    }
    let (mut se, mut n) = (0.0f64, 0usize);
    for (x, z) in a.px.iter().zip(&b.px) {
        se += (*x as f64 - *z as f64).powi(2);
        n += 1;
    }
    (10.0 * (255.0f64 * 255.0 / (se / n as f64).max(1e-9)).log10()) as f32
}

fn decode_header(audio: &[f32], rate: u32) -> Option<Picture> {
    let mut d = Decoder::new(rate);
    let mut best: Option<Picture> = None;
    let mut keep = |p: Picture| {
        if best.as_ref().is_none_or(|b| p.rows > b.rows) {
            best = Some(p);
        }
    };
    for c in audio.chunks(4096).chain(std::iter::once(&vec![0.0; 2 * rate as usize][..])) {
        for e in d.feed(c) {
            if std::env::var("WEAK_VERBOSE").is_ok() {
                match &e {
                    Event::Started { mode, offset_hz } => eprintln!("  start {} {offset_hz:+.0} Hz", mode.name),
                    Event::Finished(p) => eprintln!("  done {} {}/{} cut {} sync {:.0}%", p.mode.name, p.rows, p.height, p.cut_short, p.sync_ok * 100.0),
                    _ => {}
                }
            }
            if let Event::Finished(p) = e {
                keep(p);
            }
        }
    }
    if let Some(p) = d.abort() {
        keep(p);
    }
    best
}

fn decode_start(audio: &[f32], rate: u32) -> Option<Picture> {
    let mut r = Recorder::new(rate);
    r.feed(audio);
    r.decode(None).map(|g| g.0)
}

fn save(p: &Picture, name: &str) {
    let Ok(dir) = std::env::var("WEAK_PNG") else { return };
    let f = std::fs::File::create(format!("{dir}/{name}.png")).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), p.width as u32, p.height as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&p.px).unwrap();
}

fn main() {
    let snrs: Vec<f32> = std::env::var("WEAK_SNR")
        .unwrap_or("10,6,3,0,-2,-4".into())
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let files: Vec<String> = std::env::args().skip(1).collect();
    // (name, rate, audio, reference picture)
    let mut cases: Vec<(String, u32, Vec<f32>, Picture)> = Vec::new();
    if files.is_empty() {
        let only = std::env::var("WEAK_MODES").unwrap_or("M1,S1,R36,PD120".into());
        for m in only.split(',') {
            let mode = sstv::modes::by_name(m).unwrap();
            let card = testcard(mode);
            let rate = 12000;
            let mut a = vec![0.0; rate as usize * 2];
            a.extend(encode(&card, rate, &Options { offset_hz: 30.0, clock_ppm: 200.0, lead_s: 0.0 }));
            a.extend(vec![0.0; rate as usize * 2]);
            cases.push((m.to_string(), rate, a, card));
        }
    } else {
        for f in &files {
            let (rate, a) = sstv::wav::read(&std::fs::read(f).unwrap()).unwrap();
            let Some(clean) = decode_header(&a, rate) else {
                eprintln!("{f}: no clean picture");
                continue;
            };
            let name = std::path::Path::new(f).file_stem().unwrap().to_string_lossy().chars().take(24).collect();
            cases.push((name, rate, a, clean));
        }
    }
    println!("{:24} {:>5}  {:>14}  {:>14}", "case", "snr", "header psnr", "start psnr");
    for (name, rate, audio, reference) in &cases {
        // Signal power: the loudest 80% of 100 ms blocks.
        let mut blocks: Vec<f64> = audio.chunks(*rate as usize / 10).map(|c| c.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / c.len() as f64).collect();
        blocks.sort_by(f64::total_cmp);
        let p_sig = blocks[blocks.len() / 5..].iter().sum::<f64>() / (blocks.len() - blocks.len() / 5) as f64;
        for &snr in &snrs {
            let pn = p_sig / 10f64.powf(snr as f64 / 10.0) * (*rate as f64 / 2.0) / 2500.0;
            let sigma = pn.sqrt() as f32;
            let mut r = Rng(0x9e3779b97f4a7c15 ^ (snr.to_bits() as u64) ^ name.len() as u64);
            let noisy: Vec<f32> = audio.iter().map(|&x| x + sigma * r.gauss()).collect();
            let h = decode_header(&noisy, *rate);
            let s = decode_start(&noisy, *rate);
            let fmt = |p: &Option<Picture>| match p {
                Some(p) => format!("{:5.1} {:>3}/{:<3}", psnr(reference, p), p.rows, p.height),
                None => "    -         ".to_string(),
            };
            println!("{name:24} {snr:5.0}  {}  {}", fmt(&h), fmt(&s));
            if let Some(p) = &h {
                save(p, &format!("{name}_h{snr}"));
            }
            if let Some(p) = &s {
                save(p, &format!("{name}_s{snr}"));
            }
        }
    }
}

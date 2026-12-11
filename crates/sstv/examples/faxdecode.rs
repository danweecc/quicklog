//! Decode WeFax charts in a WAV file: `cargo run -p sstv --release --example faxdecode -- in.wav [out_dir] [lpm]`.
use sstv::wefax::{FaxDecoder, FaxEvent};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (rate, mut audio) = sstv::wav::read(&std::fs::read(&a[1]).unwrap()).unwrap();
    // FAX_SNR=dB adds noise (in 2500 Hz, against the loudest 80% of the signal).
    if let Some(snr) = std::env::var("FAX_SNR").ok().and_then(|v| v.parse::<f64>().ok()) {
        audio.extend(vec![0.0; rate as usize * 10]);
        let p = audio.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / audio.len() as f64 / 0.8;
        let sigma = (p / 10f64.powf(snr / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt();
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut u = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
        };
        for x in audio.iter_mut() {
            *x += (sigma * (-2.0 * u().ln()).sqrt() * (2.0 * std::f64::consts::PI * u()).cos()) as f32;
        }
    }
    let out = a.get(2).cloned();
    let mut d = FaxDecoder::for_audio(rate);
    d.set_lpm(a.get(3).and_then(|v| v.parse().ok()));
    let mut n = 0usize;
    let mut k = 0;
    let mut save = |p: &sstv::Picture, raw: Option<&sstv::wefax::FaxRaw>| {
        k += 1;
        println!("  {} rows {} clock {:+.0} ppm phased {}", p.mode.name, p.rows, p.clock_ppm, p.sync_ok > 0.0);
        if let Some(dir) = &out {
            let stem = std::path::Path::new(&a[1]).file_stem().unwrap().to_string_lossy().to_string();
            let f = std::fs::File::create(format!("{dir}/{stem}_{k}.png")).unwrap();
            let mut e = png::Encoder::new(std::io::BufWriter::new(f), p.width as u32, p.height as u32);
            e.set_color(if p.grey { png::ColorType::Grayscale } else { png::ColorType::Rgb });
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&p.px).unwrap();
            if let (Some(r), true) = (raw, std::env::var("FAX_RAW").is_ok()) {
                std::fs::write(format!("{dir}/{stem}_{k}.faxraw"), r.to_bytes()).unwrap();
            }
        }
    };
    for c in audio.chunks(4096) {
        n += c.len();
        let t = n as f64 / rate as f64;
        for e in d.feed_audio(c) {
            match e {
                FaxEvent::StartTone { ioc } => println!("{t:7.1}s start tone, IOC {ioc}"),
                FaxEvent::Started { mode, phased } => println!("{t:7.1}s chart: {} phased {phased}", mode.name),
                FaxEvent::Finished(p, r) => save(&p, Some(&r)),
                FaxEvent::Progress => {}
            }
        }
    }
    if let Some((p, r)) = d.finish() {
        save(&p, Some(&r));
    }
}

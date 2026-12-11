//! Write a WeFax test chart as a WAV: `cargo run -p sstv --release --example faxgen -- out.wav [lpm] [rows] [ppm]`.
//! FAXGEN_BAR=1: a black margin bar at the start of every line, as many stations send.
//! FAXGEN_IMG=file.png: send this picture (grey, 1810 wide) instead of the test chart.
//! FAXGEN_DROP=s: cut 60-300 ms of audio every `s` seconds or so (a sound path losing audio);
//! FAXGEN_DROPMS=ms: cut that much, every `s` seconds exactly (a radio's audio clock slipping).
use sstv::wefax::{encode, FaxOptions};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let lpm: u32 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(120);
    let h: usize = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(120);
    let ppm: f64 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let w = 1810;
    // A grid with a grey ramp and a circle, like a chart's lat/long lines.
    let img = std::env::var("FAXGEN_IMG").ok().map(|f| {
        let d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(f).unwrap()));
        let mut r = d.read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        let ch = buf.len() / (info.width * info.height) as usize;
        (0..info.height as usize).map(|y| (0..info.width as usize).map(|x| buf[(y * info.width as usize + x) * ch]).collect::<Vec<u8>>()).collect::<Vec<_>>()
    });
    let rows: Vec<Vec<u8>> = if let Some(img) = img { img } else { (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    let (dx, dy) = (x as f64 - w as f64 / 2.0, (y as f64 - h as f64 / 2.0) * 1.0);
                    let r = (dx * dx + dy * dy).sqrt();
                    if std::env::var("FAXGEN_BAR").is_ok() && x < w * 45 / 1000 {
                        0
                    } else if x % 150 < 3 || y % 30 < 2 || (r - h as f64 * 0.4).abs() < 2.5 {
                        0
                    } else if y < h / 6 {
                        // A grey scale, clear of the margin.
                        (x * 255 / w).max(160) as u8
                    } else {
                        255
                    }
                })
                .collect()
        })
        .collect() };
    let rate = 12000;
    let mut audio = vec![0.0; rate as usize];
    audio.extend(encode(&rows, rate, &FaxOptions { lpm, phasing: 20, clock_ppm: ppm, ..Default::default() }));
    if let Some(every) = std::env::var("FAXGEN_DROP").ok().and_then(|v| v.parse::<f64>().ok()) {
        let mut i = (rate as f64 * 25.0) as usize;
        let mut k = 1u64;
        while i + rate as usize * 10 < audio.len() {
            k = k.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let f = (k >> 11) as f64 / (1u64 << 53) as f64;
            let n = match std::env::var("FAXGEN_DROPMS").ok().and_then(|v| v.parse::<f64>().ok()) {
                Some(ms) => (rate as f64 * ms / 1000.0) as usize,
                None => (rate as f64 * (0.06 + 0.24 * f)) as usize,
            };
            audio.drain(i..i + n);
            i += (rate as f64 * every * if std::env::var("FAXGEN_DROPMS").is_ok() { 1.0 } else { 0.5 + f }) as usize;
        }
    }
    std::fs::write(&a[1], sstv::wav::write(rate, &audio)).unwrap();
}

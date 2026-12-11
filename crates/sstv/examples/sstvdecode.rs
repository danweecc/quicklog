//! Decode SSTV pictures from a WAV file into PNGs:
//! `cargo run -p sstv --release --example sstvdecode -- in.wav outdir [mode]`

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: sstvdecode in.wav outdir [mode]");
        std::process::exit(2);
    }
    let (rate, audio) = sstv::wav::read(&std::fs::read(&a[1]).expect("read wav")).expect("wav");
    let mut d = sstv::Decoder::new(rate);
    d.set_mode(a.get(3).and_then(|m| sstv::modes::by_name(m)));
    let stem = std::path::Path::new(&a[1]).file_stem().unwrap().to_string_lossy().to_string();
    let n = std::cell::Cell::new(0);
    let t0 = std::time::Instant::now();
    let save = |p: sstv::Picture, at: f64| {
        n.set(n.get() + 1);
        println!(
            "{:>7.1}s  {:10} rows {:3}/{:3}  offset {:+5.0} Hz  clock {:+6.0} ppm  sync {:3.0}%{}",
            at, p.mode.name, p.rows, p.height, p.offset_hz, p.clock_ppm, p.sync_ok * 100.0, if p.cut_short { "  (cut short)" } else { "" }
        );
        let path = format!("{}/{}_{:02}_{}.png", a[2], stem, n.get(), p.mode.short);
        let f = std::fs::File::create(path).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), p.width as u32, p.height as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&p.px).unwrap();
    };
    let mut pos = 0usize;
    for c in audio.chunks(4096).chain(std::iter::once(&vec![0.0; 2 * rate as usize][..])) {
        pos += c.len();
        for e in d.feed(c) {
            match e {
                sstv::Event::Started { mode, offset_hz } => println!("{:>7.1}s  start {} ({offset_hz:+.0} Hz)", pos as f64 / rate as f64, mode.name),
                sstv::Event::Finished(p) => save(p, pos as f64 / rate as f64),
                _ => {}
            }
        }
    }
    if let Some(p) = d.abort() {
        save(p, pos as f64 / rate as f64);
    }
    if n.get() == 0 {
        // No header: look for the line period over the whole file.
        let mut rec = sstv::record::Recorder::new(rate);
        rec.feed(&audio);
        match rec.decode(a.get(3).and_then(|m| sstv::modes::by_name(m))) {
            Some((p, _, f)) => {
                println!("no header; found {} (match {:.2})", f.mode.name, f.score);
                save(p, rec.seconds());
            }
            None => println!("no picture found"),
        }
    }
    eprintln!("{} s of audio at {rate} Hz decoded in {:.1} s", audio.len() / rate as usize, t0.elapsed().as_secs_f32());
}

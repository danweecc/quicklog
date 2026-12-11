//! Follow a saved chart's mark again: `cargo run -p sstv --release --example faxredo -- in.faxraw out.png [as_saved.png]`.
use sstv::wefax::FaxRaw;
fn png(p: &sstv::Picture, path: &str) {
    let f = std::fs::File::create(path).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), p.width as u32, p.height as u32);
    e.set_color(if p.grey { png::ColorType::Grayscale } else { png::ColorType::Rgb });
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&p.px[..p.width * p.height * p.channels()]).unwrap();
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let raw = FaxRaw::from_bytes(&std::fs::read(&a[1]).unwrap()).expect("not a fax raw file");
    if let Some(f) = a.get(3) {
        png(&raw.pic, f);
    }
    let p = if std::env::var("FAX_RETIDY").is_ok() { raw.retidy().expect("no mark") } else { raw.redecode().expect("nothing decoded").0 };
    println!("{} rows {} clock {:+.0} ppm", p.mode.name, p.rows, p.clock_ppm);
    png(&p, &a[2]);
}

//! Noise-reduction bench: test cards (or a picture, `nrbench MODE [in.png]`) sent with
//! noise, decoded from the header, compared with the picture sent: PSNR with no
//! smoothing, with the automatic amount, and with twice it.
//! NR_PNG=dir writes the decodes side by side; NR_SNR="10,5,2,0" picks the SNRs (dB in
//! 2500 Hz).

use sstv::encode::{encode, Options};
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
    let se: f64 = a.px.iter().zip(&b.px).map(|(x, z)| (*x as f64 - *z as f64).powi(2)).sum();
    (10.0 * (255.0f64 * 255.0 / (se / a.px.len() as f64).max(1e-9)).log10()) as f32
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = sstv::modes::by_name(args.get(1).map(|s| s.as_str()).unwrap_or("S1")).unwrap();
    let mut card = sstv::testcard::testcard(mode);
    if let Some(f) = args.get(2) {
        let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(f).unwrap()));
        let mut r = dec.read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        let ch = info.color_type.samples();
        for y in 0..mode.height.min(info.height as usize) {
            for x in 0..mode.width.min(info.width as usize) {
                for k in 0..3 {
                    card.px[(y * mode.width + x) * 3 + k] = buf[(y * info.width as usize + x) * ch + k];
                }
            }
        }
    }
    let rate = 12000u32;
    let mut clean = vec![0.0; rate as usize];
    clean.extend(encode(&card, rate, &Options { offset_hz: 20.0, clock_ppm: 100.0, lead_s: 0.0 }).into_iter().map(|s| s * 0.5));
    clean.extend(vec![0.0; rate as usize]);
    let snrs: Vec<f32> = std::env::var("NR_SNR").unwrap_or("15,10,6,3,1".into()).split(',').filter_map(|s| s.parse().ok()).collect();
    println!("{:>5} {:>6} {:>7} {:>7} {:>7}", "snr", "noise", "off", "auto", "x2");
    for snr in snrs {
        let sigma = (0.125 / 10f64.powf(snr as f64 / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt() as f32;
        let mut r = Rng(0x9e3779b97f4a7c15 ^ snr.to_bits() as u64);
        let a: Vec<f32> = clean.iter().map(|&x| x + sigma * r.gauss()).collect();
        let mut d = Decoder::new(rate);
        let mut got = None;
        for c in a.chunks(4096).chain(std::iter::once(&vec![0.0; 2 * rate as usize][..])) {
            for e in d.feed(c) {
                if let Event::Finished(p) = e {
                    got = Some((p, d.take_raw().unwrap()));
                }
            }
        }
        let Some((p, raw)) = got else {
            println!("{snr:5} none");
            continue;
        };
        let off = raw.render(0.0, 0.0, 0.0);
        let x2 = raw.render(0.0, 0.0, 2.0);
        println!("{snr:5} {:6.1} {:7.2} {:7.2} {:7.2}  smoothing {:?}", p.noise, psnr(&card, &off), psnr(&card, &p), psnr(&card, &x2), sstv::picture::smoothing(p.noise, 1.0));
        if let Ok(dir) = std::env::var("NR_PNG") {
            let (w, h) = (mode.width, mode.height);
            let pics = [&card, &off, &p, &x2];
            let ww = w * 4 + 30;
            let mut out = vec![255u8; ww * h * 3];
            for (i, q) in pics.iter().enumerate() {
                for y in 0..h {
                    let d0 = (y * ww + i * (w + 10)) * 3;
                    out[d0..d0 + w * 3].copy_from_slice(&q.px[y * w * 3..(y + 1) * w * 3]);
                }
            }
            let f = std::fs::File::create(format!("{dir}/nr_{}_{snr}.png", mode.short)).unwrap();
            let mut e = png::Encoder::new(std::io::BufWriter::new(f), ww as u32, h as u32);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&out).unwrap();
        }
    }
}

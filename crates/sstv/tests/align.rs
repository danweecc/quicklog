//! Horizontal alignment: colour-bar edges land where they were sent.
use sstv::encode::{encode, Options};
use sstv::testcard::testcard;
use sstv::{Decoder, Event, MODES};

#[test]
fn bar_edges_line_up() {
    for (rate, m) in [48000u32, 8000].into_iter().flat_map(|r| MODES.iter().map(move |m| (r, m))) {
        let card = testcard(m);
        let audio = encode(&card, rate, &Options { lead_s: 0.3, ..Default::default() });
        let mut d = Decoder::new(rate);
        let mut pic = None;
        for c in audio.chunks(4096).chain(std::iter::once(&vec![0.0; 2 * rate as usize][..])) {
            for e in d.feed(c) {
                if let Event::Finished(p) = e {
                    pic = Some(p);
                }
            }
        }
        let p = pic.expect("a picture");
        // Row 10, blue channel: 255 on white, 0 on yellow; edge at width/8.
        let y = 10;
        let row: Vec<f32> = (0..p.width).map(|x| p.pixel(x, y)[2] as f32).collect();
        let cross = (1..p.width / 4).find(|&x| row[x] < 128.0).unwrap() as f32;
        let want = (p.width / 8) as f32;
        // Green at the right edge (Robot chroma reading the sync).
        let last = p.pixel(p.width - 1, y);
        println!("{rate} {:6} edge at {cross} want {want}  last px {last:?}", m.short);
        assert!((cross - want).abs() <= 1.5, "{} at {rate}: edge {cross}, want {want}", m.short);
        assert!(last.iter().all(|&c| c < 60), "{} at {rate}: right edge {last:?}", m.short);
    }
}

/// A forced mode starts on the sync pulses when the header is missing (joined late).
#[test]
fn forced_mode_without_header() {
    for name in ["M1", "S1", "R36", "PD120"] {
        let m = sstv::modes::by_name(name).unwrap();
        let card = testcard(m);
        let rate = 48000;
        let mut audio = encode(&card, rate, &Options { lead_s: 0.0, clock_ppm: 400.0, ..Default::default() });
        // Join 3 s into the picture: no header heard.
        audio.drain(..3 * rate as usize);
        let mut d = Decoder::new(rate);
        d.set_mode(Some(m));
        let mut pics = Vec::new();
        for c in audio.chunks(4096).chain(std::iter::once(&vec![0.0; 2 * rate as usize][..])) {
            for e in d.feed(c) {
                if let Event::Finished(p) = e {
                    pics.push(p);
                }
            }
        }
        pics.extend(d.abort());
        assert!(!pics.is_empty(), "{name}: no picture");
        let p = &pics[0];
        let rows_left = (m.duration_s() - 3.0 + 0.91) / m.line_s() * (m.height / m.lines()) as f64;
        println!("{name}: {} rows (about {rows_left:.0} were left), {:.0} ppm", p.rows, p.clock_ppm);
        assert_eq!(p.mode.vis, m.vis);
        assert!(p.rows as f64 > rows_left - 6.0 * (m.height / m.lines()) as f64, "{name}: {} rows", p.rows);
        assert!((p.clock_ppm - 400.0).abs() < 80.0, "{name}: {} ppm", p.clock_ppm);
    }
}

/// Noise alone never starts a picture in a forced mode.
#[test]
fn forced_mode_ignores_noise() {
    let rate = 12000;
    let mut seed = 99u64;
    let noise: Vec<f32> = (0..60 * rate)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.5
        })
        .collect();
    for name in ["M1", "S1", "R36", "PD120"] {
        let mut d = Decoder::new(rate as u32);
        d.set_mode(sstv::modes::by_name(name));
        let started = noise.chunks(2048).flat_map(|c| d.feed(c)).filter(|e| matches!(e, Event::Started { .. })).count();
        assert_eq!(started, 0, "{name}");
    }
}

/// Drawing a finished picture again: no change gives the same picture; a slant added by
/// hand and taken away again gives it back too; a shift moves the bars.
#[test]
fn redraw_with_manual_slant() {
    let m = sstv::modes::by_name("S1").unwrap();
    let audio = encode(&testcard(m), 12000, &Options { lead_s: 0.3, clock_ppm: 500.0, ..Default::default() });
    let mut d = Decoder::new(12000);
    let mut pic = None;
    for c in audio.chunks(4096).chain(std::iter::once(&vec![0.0; 24000][..])) {
        for e in d.feed(c) {
            if let Event::Finished(p) = e {
                pic = Some(p);
            }
        }
    }
    let p = pic.unwrap();
    let raw = d.take_raw().expect("raw kept");
    assert_eq!(raw.render(0.0, 0.0, 1.0).px, p.px);
    let skewed = raw.render(1000.0, 0.0, 1.0);
    assert!((skewed.clock_ppm - 1500.0).abs() < 100.0, "{}", skewed.clock_ppm);
    assert_ne!(skewed.px, p.px);
    let shifted = raw.render(0.0, 10.0, 1.0);
    let cross = (15..80).find(|&x| shifted.pixel(x, 10)[2] < 128).unwrap();
    assert_eq!(cross, 50, "bar edge moved 10 px right");
}

/// A recording that skips (or repeats) a few ms of audio mid-picture: the lines after the
/// jump are found again and line up with the ones before it.
#[test]
fn timing_jump_mid_picture() {
    for (name, jump_ms) in [("PD120", -15.0f64), ("PD120", 6.0), ("M1", -20.0), ("R36", 12.0)] {
        let m = sstv::modes::by_name(name).unwrap();
        let card = testcard(m);
        let rate = 48000;
        let clean = encode(&card, rate, &Options { lead_s: 0.3, ..Default::default() });
        let mut audio = clean.clone();
        let at = (0.3 + 0.91 + m.duration_s() * 0.6) as usize * rate as usize;
        let n = (jump_ms.abs() * 1e-3 * rate as f64) as usize;
        if jump_ms < 0.0 {
            audio.drain(at..at + n);
        } else {
            let dup: Vec<f32> = audio[at - n..at].to_vec();
            audio.splice(at..at, dup);
        }
        let decode = |audio: &[f32]| {
            let mut d = Decoder::new(rate);
            let mut pic = None;
            for c in audio.chunks(4096).chain(std::iter::once(&vec![0.0; 2 * rate as usize][..])) {
                for e in d.feed(c) {
                    if let Event::Finished(p) = e {
                        pic = Some(p);
                    }
                }
            }
            pic.expect("a picture")
        };
        let (want, p) = (decode(&clean), decode(&audio));
        assert!(!p.cut_short, "{name} {jump_ms} ms: cut short at {} rows", p.rows);
        // The bottom of the picture (after the jump) as without it.
        let rows = p.height * 9 / 10..p.height;
        let mut diff = 0.0;
        for y in rows.clone() {
            for x in 0..p.width {
                for c in 0..3 {
                    diff += (p.pixel(x, y)[c] as f64 - want.pixel(x, y)[c] as f64).abs();
                }
            }
        }
        diff /= (rows.len() * p.width * 3) as f64;
        println!("{name} {jump_ms:+} ms: bottom differs by {diff:.1} on average, sync {:.0}%", p.sync_ok * 100.0);
        assert!(diff < 4.0, "{name} {jump_ms} ms: bottom differs by {diff:.1}");
    }
}

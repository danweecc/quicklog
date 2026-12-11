//! What Auto makes of a WeFax broadcast: a chart is fed through the SSTV decoder (VIS
//! headers), the fax decoder and the header-less check every 10 s over the last 25 s
//! (WeFax line rate first, then SSTV), as the app does; anything taken for SSTV is
//! printed, with the line rate measured every 10 s.
//! - `faxauto chart.png [snr_db] [skip_s]`: the chart (PNG, grey, 1810 wide) sent as
//!   WeFax with start tone and phasing; skip_s tunes in that far into it.
//! - `faxauto chart.faxraw [snr_db] [skip_s]`: a real chart's levels sent again as audio
//!   (from its first line: no start tone or phasing, as when tuned in late).
//! - `faxauto picture.wav [snr_db]`: any recording, e.g. SSTV, to check it is not taken
//!   for a chart.
//! - `FAXAUTO_TONES=1 faxauto`: start and stop tones alone, mistuned, in noise.
use sstv::decode::{Decoder, Event};
use sstv::record::Recorder;
use sstv::wefax::{encode, FaxDecoder, FaxEvent, FaxOptions};

/// The start, stop tones alone (square FM between black and white, mistuned by `off`),
/// with noise: any SSTV header the decoder takes from them.
fn tones() {
    let rate = 12000u32;
    let mut seed = 7u64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut hits = 0;
    let mut runs = 0;
    for tone in [300.0f64, 675.0, 450.0] {
        for snr in [99.0f64, 10.0, 3.0, 0.0] {
            for off in (-10..=10).map(|k| k as f64 * 20.0) {
                for after in [1500.0f64, 2300.0] {
                    let mut a = Vec::new();
                    let mut ph = 0.0f64;
                    let n = rate as usize * 12;
                    for i in 0..n {
                        let t = i as f64 / rate as f64;
                        let f = if t < 1.0 {
                            0.0
                        } else if t < 6.0 {
                            if ((t * tone * 2.0) as u64) % 2 == 0 { 1500.0 } else { 2300.0 }
                        } else {
                            after
                        };
                        ph += 2.0 * std::f64::consts::PI * (f + off) / rate as f64;
                        let s = if f > 0.0 { 0.5 * ph.sin() } else { 0.0 };
                        let sd = (0.125 / 10f64.powf(snr / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt();
                        let (u, q) = (rnd().max(1e-12), rnd());
                        a.push((s + sd * (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * q).cos()) as f32);
                    }
                    let mut d = Decoder::new(rate);
                    runs += 1;
                    for (i, c) in a.chunks(1200).enumerate() {
                        for e in d.feed(c) {
                            if let Event::Started { mode, offset_hz } = e {
                                hits += 1;
                                println!("tone {tone} snr {snr} off {off:+} then {after}: {} at {:.1} s (offset {offset_hz:.0})", mode.short, i as f64 * 0.1);
                            }
                        }
                    }
                }
            }
        }
    }
    println!("{hits} false headers in {runs} runs");
}

fn main() {
    if std::env::var("FAXAUTO_TONES").is_ok() {
        return tones();
    }
    let a: Vec<String> = std::env::args().collect();
    // A recording (SSTV, to check it is not taken for a chart), with noise added.
    if a[1].ends_with(".wav") {
        let (rate, mut audio) = sstv::wav::read(&std::fs::read(&a[1]).unwrap()).unwrap();
        if let Some(snr) = a.get(2).and_then(|v| v.parse::<f64>().ok()) {
            let peak = audio.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-9);
            let s = (0.125 / 10f64.powf(snr / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt();
            let mut seed = 5u64;
            for v in audio.iter_mut() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let u = ((seed >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let q = (seed >> 11) as f64 / (1u64 << 53) as f64;
                *v = *v / peak * 0.5 + (s * (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * q).cos()) as f32;
            }
        }
        return run(&audio, rate, 0.0);
    }
    // A real chart's levels (.faxraw), sent again as audio: the noise and fading heard
    // stay in its frequency.
    if a[1].ends_with(".faxraw") {
        let raw = sstv::wefax::FaxRaw::from_bytes(&std::fs::read(&a[1]).unwrap()).unwrap();
        let (lv, srate) = raw.levels();
        let rate = 12000u32;
        let skip: f64 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let mut audio = vec![0.0f32; rate as usize * 2];
        let n = (lv.len() as f64 * rate as f64 / srate as f64) as usize;
        let mut ph = 0.0f64;
        for i in 0..n {
            let l = lv[((i as f64 * srate as f64 / rate as f64) as usize).min(lv.len() - 1)] as f64 / 65535.0;
            ph += 2.0 * std::f64::consts::PI * (1500.0 + 800.0 * l) / rate as f64;
            audio.push(0.5 * ph.sin() as f32);
        }
        audio.extend(vec![0.0f32; rate as usize * 30]);
        if let Some(snr) = a.get(2).and_then(|v| v.parse::<f64>().ok()) {
            let sd = (0.125 / 10f64.powf(snr / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt();
            let mut seed = 11u64;
            for v in audio.iter_mut() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let u = ((seed >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let q = (seed >> 11) as f64 / (1u64 << 53) as f64;
                *v += (sd * (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * q).cos()) as f32;
            }
        }
        println!("{:.0} s of chart at {srate:.0} steps/s", n as f64 / rate as f64);
        return run(&audio[(skip * rate as f64) as usize..], rate, skip);
    }
    let snr: Option<f64> = a.get(2).and_then(|v| v.parse().ok());
    let skip: f64 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&a[1]).unwrap()));
    let mut r = d.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    let ch = buf.len() / (info.width * info.height) as usize;
    let w = info.width as usize;
    let rows: Vec<Vec<u8>> = (0..info.height as usize)
        .map(|y| (0..1810).map(|x| buf[(y * w + x * w / 1810) * ch]).collect())
        .collect();
    let rate = 12000u32;
    let mut audio = vec![0.0f32; rate as usize * 2];
    audio.extend(encode(&rows, rate, &FaxOptions { lpm: 120, clock_ppm: 30.0, ..Default::default() }));
    audio.extend(vec![0.0f32; rate as usize * 30]);
    let mut seed = 99u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    if let Some(snr) = snr {
        let s = (0.125 / 10f64.powf(snr / 10.0) * (rate as f64 / 2.0) / 2500.0).sqrt();
        for v in audio.iter_mut() {
            let (u, q) = (rnd().max(1e-12), rnd());
            *v = *v * 0.5 + (s * (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * q).cos()) as f32;
        }
    }
    run(&audio[(skip * rate as f64) as usize..], rate, skip);
}

fn run(audio: &[f32], rate: u32, skip: f64) {
    // FAXAUTO_DECODE=lpm:out.png: also the whole recording read as a chart at that rate.
    if let Some((lpm, out)) = std::env::var("FAXAUTO_DECODE").ok().and_then(|v| v.split_once(':').map(|(a, b)| (a.parse::<u32>().ok(), b.to_string()))) {
        if let Some((p, _)) = sstv::wefax::decode_audio(audio, rate, lpm, true).into_iter().next() {
            let f = std::fs::File::create(&out).unwrap();
            let mut e = png::Encoder::new(std::io::BufWriter::new(f), p.width as u32, p.height as u32);
            e.set_color(png::ColorType::Grayscale);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&p.px[..p.width * p.height]).unwrap();
            println!("{} rows as {}", p.rows, p.mode.name);
        }
        return;
    }
    // FAXAUTO_VIS=s: a PD 240 header put into the signal at s seconds (as if read in the
    // chart's content).
    let mut owned = audio.to_vec();
    if let Some(at) = std::env::var("FAXAUTO_VIS").ok().and_then(|v| v.parse::<f64>().ok()) {
        let h = sstv::encode::synth(&sstv::encode::vis_tones(97), rate, &sstv::encode::Options { offset_hz: 0.0, clock_ppm: 0.0, lead_s: 0.0 });
        let i = (at * rate as f64) as usize;
        for (k, v) in h.iter().enumerate() {
            if let Some(o) = owned.get_mut(i + k) {
                *o = 0.5 * v;
            }
        }
    }
    let audio = &owned[..];
    let mut dec = Decoder::new(rate);
    let mut fax = FaxDecoder::new(dec.rate, dec.scale());
    fax.listen = true;
    let mut rec = Recorder::new(rate);
    let chunk = rate as usize / 10;
    let mut next_check = 10.0;
    let mut next_rate = 0.0;
    let mut next_guard = 0.0;
    let mut seen = 0;
    let mut idle_from = 0u64;
    let (step_rate, _) = rec.step_rate();
    let mut false_hits = 0;
    for (i, c) in audio.chunks(chunk).enumerate() {
        let t = (i * chunk) as f64 / rate as f64 + skip;
        let ev = dec.feed(c);
        for e in fax.feed(dec.last_steps()) {
            match e {
                FaxEvent::StartTone { ioc } => println!("{t:7.1} s  fax start tone {ioc}"),
                FaxEvent::Started { mode, phased } => println!("{t:7.1} s  fax {} phased {phased}", mode.short),
                FaxEvent::Finished(p, _) => {
                    println!("{t:7.1} s  fax done, {} rows", p.rows);
                    fax.set_lpm(None);
                }
                FaxEvent::Progress => {}
            }
        }
        let sstv_on = !fax.busy();
        for e in ev {
            if let Event::Started { mode, .. } = e {
                println!("{t:7.1} s  SSTV header: {} (sstv {})", mode.short, if sstv_on { "ON: FALSE START" } else { "ignored" });
                if sstv_on {
                    false_hits += 1;
                }
            }
            if let Event::Finished(p) = &e {
                println!("{t:7.1} s  SSTV {} finished, {} rows", p.mode.short, p.rows);
            }
            if !sstv_on && dec.receiving() {
                dec.abort();
            }
        }
        rec.push(dec.last_steps(), dec.last_z());
        // As the app: an SSTV picture coming in that is clearly a chart (twice in a row) is
        // dropped for WeFax.
        if dec.receiving() && t >= next_guard {
            next_guard = t + 10.0;
            let chart = if rec.seconds() >= 25.0 { rec.snapshot_from(rec.position() - (25.0 * step_rate as f64) as u64).line_rate().filter(|l| l.is_clearly_fax()) } else { None };
            seen = if chart.is_some() { seen + 1 } else { 0 };
            if let Some(l) = chart.filter(|_| seen >= 2) {
                seen = 0;
                println!("{t:7.1} s  SSTV {} dropped: WeFax {} LPM", dec.picture().map(|p| p.mode.short).unwrap_or("?"), l.lpm);
                dec.abort();
                fax.set_lpm(Some(l.lpm));
                fax.start_now(576);
            }
        } else if !dec.receiving() {
            next_guard = t + 10.0;
            seen = 0;
        }
        if t >= next_rate && rec.seconds() >= 25.0 {
            next_rate = t + 10.0;
            let snap = rec.snapshot_from(rec.position() - (25.0 * step_rate as f64) as u64);
            if let Some(l) = sstv::wefax::line_rate(snap.steps(), step_rate, snap.step_rate().1) {
                println!("{t:7.1} s  line rate: fax {} {:.3}  sstv {} {:.3}  {}", l.lpm, l.fax, l.sstv_mode.short, l.sstv, if l.is_fax() { "FAX" } else { "-" });
            }
        }
        if dec.receiving() || !sstv_on {
            idle_from = rec.position();
            next_check = t + 10.0;
        } else if t >= next_check {
            next_check = t + 10.0;
            let win = (25.0 * step_rate as f64) as u64;
            if rec.position() >= idle_from + win {
                let snap = rec.snapshot_from(rec.position() - win);
                if let Some(l) = snap.fax() {
                    println!("{t:7.1} s  no start tone, but WeFax {} LPM: receiving it", l.lpm);
                    fax.set_lpm(Some(l.lpm));
                    fax.start_now(576);
                } else if let Some((p, _, f)) = snap.decode(None) {
                    let hit = f.score >= 0.2 && p.rows >= 20;
                    println!("{t:7.1} s  header-less check: {} score {:.3} rows {}{}", p.mode.short, f.score, p.rows, if hit { "  FALSE START" } else { "" });
                    if hit {
                        false_hits += 1;
                    }
                }
            }
        }
    }
    println!("false SSTV starts: {false_hits}");
}

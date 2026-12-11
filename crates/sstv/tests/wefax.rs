//! WeFax: generated charts through the decoder.

use sstv::wefax::{encode, FaxDecoder, FaxEvent, FaxOptions};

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

/// A chart: white, with black vertical lines every 100 px, a black diagonal and a black
/// band down the left 5%.
fn chart(w: usize, h: usize) -> Vec<Vec<u8>> {
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    let black = x % 100 < 6 || (x as i64 - (y as i64 * 3) % w as i64).abs() < 4 || x > w / 3 && x < w / 3 + 80 && y % 4 < 1;
                    if black { 0 } else { 255 }
                })
                .collect()
        })
        .collect()
}

/// Decode audio; the finished charts and the phasing/start flags.
fn decode(audio: &[f32], rate: u32, lpm: Option<u32>) -> Vec<(sstv::Picture, bool)> {
    let mut d = FaxDecoder::for_audio(rate);
    d.set_lpm(lpm);
    let mut out = Vec::new();
    let mut phased = false;
    for c in audio.chunks(4096) {
        for e in d.feed_audio(c) {
            match e {
                FaxEvent::Started { phased: p, .. } => phased = p,
                FaxEvent::Finished(p, _) => out.push((p, phased)),
                _ => {}
            }
        }
    }
    if let Some((p, _)) = d.finish() {
        out.push((p, phased));
    }
    out
}

/// Mean absolute difference (0..255) between the chart and the decode, best over a few
/// rows of vertical offset.
fn diff(want: &[Vec<u8>], got: &sstv::Picture) -> f32 {
    let mut best = f32::MAX;
    for dy in -2i64..=2 {
        let (mut s, mut n) = (0.0f64, 0usize);
        for y in 0..got.rows {
            let yy = y as i64 + dy;
            if yy < 0 || yy as usize >= want.len() {
                continue;
            }
            let r = &want[yy as usize];
            for x in 0..got.width {
                let wx = x * r.len() / got.width;
                s += (r[wx] as f64 - got.px[y * got.width + x] as f64).abs();
                n += 1;
            }
        }
        if n > 0 {
            best = best.min((s / n as f64) as f32);
        }
    }
    best
}

fn noisy(a: &[f32], snr_db: f32, rate: u32, seed: u64) -> Vec<f32> {
    // Signal power 0.125 (amplitude 0.5); SNR in 2500 Hz.
    let pn = 0.125 / 10f64.powf(snr_db as f64 / 10.0) * (rate as f64 / 2.0) / 2500.0;
    let s = pn.sqrt() as f32;
    let mut r = Rng(seed);
    a.iter().map(|&x| x + s * r.gauss()).collect()
}

#[test]
fn chart_with_apt_and_clock_error() {
    let rate = 12000;
    let rows = chart(1810, 120);
    let mut a = vec![0.0; rate as usize];
    a.extend(encode(&rows, rate, &FaxOptions { clock_ppm: 150.0, ..Default::default() }));
    let a = noisy(&a, 15.0, rate, 7);
    let got = decode(&a, rate, None);
    assert_eq!(got.len(), 1, "{} charts", got.len());
    let (p, phased) = &got[0];
    assert!(phased);
    assert_eq!(p.mode.short, "FAX120");
    assert!((p.rows as i64 - 120).abs() <= 1, "rows {}", p.rows);
    assert!((p.clock_ppm - 150.0).abs() < 40.0, "ppm {}", p.clock_ppm);
    let d = diff(&rows, p);
    assert!(d < 20.0, "diff {d}");
}

#[test]
fn line_rate_and_ioc_from_the_signal() {
    let rate = 11025;
    for (lpm, ioc) in [(60, 576), (90, 288), (240, 576)] {
        let w = if ioc == 288 { 905 } else { 1810 };
        let rows = chart(w, 50);
        let a = encode(&rows, rate, &FaxOptions { lpm, ioc, phasing: 30 * lpm as usize / 60 + 2, ..Default::default() });
        let got = decode(&a, rate, None);
        assert_eq!(got.len(), 1, "{lpm}/{ioc}: {} charts", got.len());
        let p = &got[0].0;
        assert_eq!((p.mode.lpm(), p.mode.ioc()), (lpm, ioc));
        assert!((p.rows as i64 - 50).abs() <= 1, "{lpm}/{ioc}: rows {}", p.rows);
        let d = diff(&rows, p);
        assert!(d < 20.0, "{lpm}/{ioc}: diff {d}");
    }
}

#[test]
fn started_by_hand_without_apt() {
    let rate = 12000;
    let rows = chart(1810, 40);
    let a = encode(&rows, rate, &FaxOptions { apt: false, ..Default::default() });
    let mut d = FaxDecoder::for_audio(rate);
    d.set_lpm(Some(120));
    d.start_now(576);
    for c in a.chunks(4096) {
        d.feed_audio(c);
    }
    let (p, raw) = d.finish().unwrap();
    assert!((p.rows as i64 - 40).abs() <= 1, "rows {}", p.rows);
    // No phasing: the lines start where the receive did (here the chart's start, give
    // or take the filter's delay); the shift set by hand puts them right.
    let best = (-20..=20).map(|sh| diff(&rows, &raw.render(0.0, sh as f64))).fold(f32::MAX, f32::min);
    assert!(best < 20.0, "diff {best}");
    let moved = raw.render(0.0, 100.0);
    assert_eq!(moved.rows, p.rows);
}

#[test]
fn noise_starts_nothing() {
    let rate = 12000;
    let a = noisy(&vec![0.0; rate as usize * 120], 0.0, rate, 3);
    assert!(decode(&a, rate, None).is_empty());
}

/// A chart like many stations send: white, with a black bar at the start of every line
/// (here 4.5% of it), content, and black-on-white phasing.
fn barred(w: usize, h: usize) -> Vec<Vec<u8>> {
    let bar = w * 45 / 1000;
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    let black = x < bar || (x > bar && (x % 150 < 3 || (x as i64 - (y as i64 * 5) % w as i64).abs() < 3 || y % 50 < 2));
                    if black { 0 } else { 255 }
                })
                .collect()
        })
        .collect()
}

/// Share of rows (after the first few) whose first 3% is black: the bar kept at the left.
fn bar_kept(p: &sstv::Picture) -> f32 {
    let w = p.width * 3 / 100;
    let mut ok = 0;
    let rows = 10..p.rows;
    for y in rows.clone() {
        let dark = (0..w).filter(|&x| p.px[y * p.width + x] < 100).count();
        if dark * 10 >= w * 8 {
            ok += 1;
        }
    }
    ok as f32 / rows.len() as f32
}

#[test]
fn margin_bar_holds_through_lost_audio_and_drift() {
    let rate = 12000;
    let rows = barred(1810, 300);
    // Phasing as some stations send it: black pulse on white, here simply the bar.
    let mut a = vec![0.0; rate as usize];
    a.extend(encode(&rows, rate, &FaxOptions { clock_ppm: 120.0, phasing: 0, ..Default::default() }));
    // The sound path loses audio now and then (60 to 300 ms at a time).
    let mut lost = Vec::new();
    let mut r = Rng(11);
    let mut i = rate as usize * 30;
    while i < a.len() - rate as usize * 20 {
        let n = (rate as f64 * (0.06 + 0.24 * r.next())) as usize;
        lost.push(n);
        a.drain(i..i + n);
        i += rate as usize * (15 + (20.0 * r.next()) as usize);
    }
    let a = noisy(&a, 12.0, rate, 5);
    let got = decode(&a, rate, None);
    assert_eq!(got.len(), 1, "{} charts", got.len());
    let p = &got[0].0;
    let kept = bar_kept(p);
    assert!(kept > 0.97, "bar at the left in {:.1}% of rows ({} gaps)", kept * 100.0, lost.len());
    // And its edge straight: the rows (but the few a gap cuts through) all end the bar
    // within a pixel of each other.
    let straight = bar_straight(p);
    assert!(straight > 0.97, "bar edge within a pixel on {:.1}% of rows", straight * 100.0);
}

#[test]
fn margin_bar_straight_through_audio_clock_slips() {
    // A radio whose audio clock runs off drops a few milliseconds now and then to keep up:
    // the chart slips a little sideways each time, which tracking alone smooths into a
    // wavy edge.
    let rate = 12000;
    let rows = barred(1810, 300);
    let mut a = vec![0.0; rate as usize];
    a.extend(encode(&rows, rate, &FaxOptions { clock_ppm: 120.0, phasing: 0, ..Default::default() }));
    let mut i = rate as usize * 30;
    while i < a.len() - rate as usize * 10 {
        a.drain(i..i + rate as usize * 55 / 10000);
        i += rate as usize * 40;
    }
    let a = noisy(&a, 12.0, rate, 9);
    let got = decode(&a, rate, None);
    assert_eq!(got.len(), 1, "{} charts", got.len());
    let straight = bar_straight(&got[0].0);
    assert!(straight > 0.97, "bar edge within a pixel on {:.1}% of rows", straight * 100.0);
}

/// Share of rows whose bar ends within a pixel of the most common place, the end taken
/// where the row first stays light (a 5-pixel mean, so noise does not move it). Rows
/// dark all through (the chart's ruled lines) are left out.
fn bar_straight(p: &sstv::Picture) -> f32 {
    let lim = p.width / 10;
    let g = |y: usize, x: usize| p.px[y * p.width + x] as u32;
    let ends: Vec<usize> = (10..p.rows)
        .filter_map(|y| (2..lim).find(|&x| (x..x + 5).map(|x| g(y, x)).sum::<u32>() > 5 * 128))
        .collect();
    let mut sorted = ends.clone();
    sorted.sort();
    let med = sorted[sorted.len() / 2];
    ends.iter().filter(|&&e| e.abs_diff(med) <= 1).count() as f32 / ends.len() as f32
}

#[test]
fn margin_bar_found_without_phasing() {
    let rate = 12000;
    let rows = barred(1810, 120);
    let a = encode(&rows, rate, &FaxOptions { apt: false, clock_ppm: -200.0, ..Default::default() });
    // Started by hand a third of a line into the chart.
    let a = &a[rate as usize / 6..];
    let mut d = FaxDecoder::for_audio(rate);
    d.set_lpm(Some(120));
    d.start_now(576);
    for c in a.chunks(4096) {
        d.feed_audio(c);
    }
    let (p, _) = d.finish().unwrap();
    let kept = bar_kept(&p);
    assert!(kept > 0.9, "bar at the left in {:.1}% of rows", kept * 100.0);
}

/// Tuned in late (no start tone or phasing): the chart is told from an SSTV picture by its
/// line rate, so Auto does not take it for Robot 36 (or any other mode); SSTV pictures,
/// PD 240 (a line period of exactly a second, as 60 LPM) among them, are not taken for
/// charts.
#[test]
fn chart_without_apt_is_not_sstv() {
    let rate = 12000;
    let a = encode(&barred(1810, 60), rate, &FaxOptions { apt: false, clock_ppm: 40.0, ..Default::default() });
    for (snr, seed) in [(None, 0), (Some(3.0), 7)] {
        let a = snr.map(|s| noisy(&a, s, rate, seed)).unwrap_or_else(|| a.clone());
        let mut r = sstv::record::Recorder::new(rate);
        r.feed(&a[..rate as usize * 25]);
        let l = r.fax().unwrap_or_else(|| panic!("{snr:?} dB: not seen as WeFax: {:?}", sstv::wefax::line_rate(r.steps(), r.step_rate().0, r.step_rate().1)));
        assert_eq!(l.lpm, 120);
        assert!(r.decode(None).is_none(), "{snr:?} dB: taken for SSTV");
    }
    for m in ["R36", "S1", "M1", "PD120", "PD240"] {
        let mode = sstv::modes::by_name(m).unwrap();
        let o = sstv::encode::Options { offset_hz: 40.0, clock_ppm: 100.0, lead_s: 0.0 };
        let s = sstv::encode::encode(&sstv::testcard::testcard(mode), rate, &o);
        for (snr, seed) in [(None, 0), (Some(0.0), 9)] {
            let s = snr.map(|v| noisy(&s, v, rate, seed)).unwrap_or_else(|| s.clone());
            let mut r = sstv::record::Recorder::new(rate);
            let mid = s.len() / 3;
            r.feed(&s[mid..(mid + rate as usize * 25).min(s.len())]);
            assert!(r.fax().is_none(), "{m} at {snr:?} dB taken for WeFax: {:?}", sstv::wefax::line_rate(r.steps(), r.step_rate().0, r.step_rate().1));
        }
    }
}

/// A nearly blank chart whose only content is thin grid lines a sixth of a line apart (as
/// heard off the air, 2026-12-10): it repeats at many periods, PD 240's second among them, but
/// it has no sync pulse, so it is WeFax, not PD 240.
#[test]
fn grid_chart_is_not_pd240() {
    let rate = 12000;
    let w = 1810;
    let rows: Vec<Vec<u8>> = (0..60).map(|_| (0..w).map(|x| if x % (w / 6) < 4 { 0 } else { 255 }).collect()).collect();
    let a = encode(&rows, rate, &FaxOptions { lpm: 90, apt: false, ..Default::default() });
    let a = noisy(&a, 6.0, rate, 5);
    let mut r = sstv::record::Recorder::new(rate);
    r.feed(&a[..rate as usize * 30]);
    assert!(r.fax().is_some(), "not seen as WeFax: {:?}", r.line_rate());
    assert!(r.decode(None).is_none(), "taken for SSTV");
}

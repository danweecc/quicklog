//! SSTV and WeFax receiver worker. Reads one receiver's demodulated audio over TCI (receive
//! only: `audio_start`, nothing else is changed on the radio), decodes pictures and
//! weather charts on its own thread and saves each one as a PNG in the data folder's
//! `sstv` folder.

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use radio::tci::{AudioFrame, Command, TciClient};
use sstv::record::Recorder;
use sstv::pace::Pacer;
use sstv::wefax::{FaxDecoder, FaxEvent, FaxRaw};
use sstv::{Decoder, Event, Picture};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Pictures kept in the gallery.
pub const KEEP: usize = 40;
/// A picture cut short is kept only if it has at least this many rows.
const MIN_ROWS: usize = 24;

pub struct Received {
    pub pic: Arc<Picture>,
    /// When reception ended (UTC).
    pub when: chrono::DateTime<chrono::Utc>,
    pub file: Option<PathBuf>,
    /// The receiver it came from (TCI trx, 0 = RX1); None: from a file, or saved before
    /// receivers were recorded.
    pub rx: Option<u32>,
}

#[derive(Default)]
pub struct View {
    /// The receiver the audio comes from (TCI trx), None without a radio link.
    pub receiver: Option<u32>,
    /// Audio is arriving.
    pub live: bool,
    pub rate: u32,
    /// Audio level, dBFS (RMS over the last block).
    pub level_db: f32,
    /// The picture coming in.
    pub current: Option<Arc<Picture>>,
    /// Bumped whenever `current` changes.
    pub version: u64,
    /// Newest first.
    pub gallery: Vec<Arc<Received>>,
    pub gallery_version: u64,
    pub note: String,
    /// The newest decoded picture's audio, so it can be redrawn with the slant and
    /// position set by hand: (gallery key, data).
    pub raw: Option<(usize, Arc<AnyRaw>)>,
    /// Its slant, shift and smoothing as last set by hand (kept beside its recording),
    /// None: as received.
    pub raw_adj: Option<(f64, f64, f32)>,
    /// A gallery picture was replaced by a redrawn one: (old key, new key).
    pub replaced: Option<(usize, usize)>,
    /// Seconds of signal kept for decoding after the fact (up to sstv::record::MAX_S).
    pub buffered_s: f64,
    /// The buffer is being decoded.
    pub searching: bool,
    /// A receive started by hand (no header): seconds since Start.
    pub manual: Option<f64>,
    /// The manual receive's picture is complete (set by the decoding thread).
    manual_done: bool,
    /// The background check found a picture whose header was missed: (where to start
    /// decoding in the recording, what was found). Set by the checking thread.
    auto_found: Option<(u64, String)>,
    /// The background check found a WeFax chart coming in (no start tone heard): its
    /// lines a minute. Set by the checking thread.
    auto_fax: Option<u32>,
    /// The background check is running.
    auto_checking: bool,
    /// Pictures are kept as received, not smoothed (from the settings).
    pub no_smoothing: bool,
    /// A saved picture's recording is being read (its gallery key).
    pub loading_raw: Option<usize>,
    /// A WeFax start tone or phasing is being heard (before the chart's first line).
    pub fax_status: Option<String>,
    /// A WeFax chart is coming in or being started.
    pub fax_busy: bool,
}

/// What a finished picture was decoded from, to draw it again by hand.
pub enum AnyRaw {
    Sstv(sstv::decode::Raw),
    Fax(FaxRaw),
}

impl AnyRaw {
    fn render(&self, ppm: f64, shift: f64, nr: f32) -> Picture {
        match self {
            AnyRaw::Sstv(r) => r.render(ppm, shift, nr),
            AnyRaw::Fax(r) => r.render(ppm, shift),
        }
    }
}

pub fn key(r: &Arc<Received>) -> usize {
    Arc::as_ptr(r) as usize
}

/// Take a picture out of the gallery and delete its saved file (and its chart's levels).
pub fn delete(view: &Arc<Mutex<View>>, k: usize) {
    let Ok(mut v) = view.lock() else { return };
    let Some(i) = v.gallery.iter().position(|g| key(g) == k) else { return };
    let g = v.gallery.remove(i);
    v.gallery_version += 1;
    if v.raw.as_ref().is_some_and(|r| r.0 == k) {
        v.raw = None;
    }
    drop(v);
    if let Some(f) = &g.file {
        if let Err(e) = std::fs::remove_file(f) {
            crate::app::journal(&format!("SSTV: could not delete {}: {e}", f.display()));
        }
        if let Some(stem) = f.file_stem() {
            let _ = std::fs::remove_file(folder().join("raw").join(stem).with_extension("faxraw"));
            let _ = std::fs::remove_file(folder().join("raw").join(stem).with_extension("wav"));
            let _ = std::fs::remove_file(folder().join("raw").join(stem).with_extension("adj"));
        }
    }
}

pub enum Ctl {
    /// Decode in this mode (None: from the VIS header, and WeFax from its start tone).
    Mode(Option<&'static sstv::Mode>),
    /// Stop the picture coming in (it is kept if it has enough rows).
    Abort,
    /// Decode a WAV file (its pictures go to the gallery).
    File(PathBuf),
    /// Redraw the newest picture with this slant (ppm), shift (pixels) and noise smoothing
    /// (1: as much as the noise measured calls for, 0: none) and save it again.
    Adjust { ppm: f64, shift: f64, nr: f32 },
    /// Look for a picture in the last few minutes of signal, header or not.
    DecodeBuffer,
    /// Make this gallery picture (key, its PNG) adjustable from its saved recording.
    LoadRaw(usize, PathBuf),
    /// Start a receive now, without waiting for a header: the signal from here on is
    /// decoded every few seconds (mode from the dropdown, or found from the line period)
    /// and shown as it comes in. Abort ends it and keeps the picture.
    StartRx,
    Stop,
}

pub struct SstvRx {
    ctl: Sender<Ctl>,
    frames: Sender<AudioFrame>,
    pub view: Arc<Mutex<View>>,
}

pub fn folder() -> PathBuf {
    crate::settings::data_dir().join("sstv")
}

impl SstvRx {
    pub fn start(notify: Arc<dyn Fn() + Send + Sync>) -> SstvRx {
        // A minute or more of audio, so a slow moment never loses any.
        let (frames, frx) = bounded::<AudioFrame>(4096);
        let (ctl, crx) = unbounded();
        let view = Arc::new(Mutex::new(View { gallery: load_saved(), gallery_version: 1, ..Default::default() }));
        let v = view.clone();
        std::thread::Builder::new()
            .name("sstv".into())
            .spawn(move || worker(frx, crx, v, notify))
            .expect("spawn sstv decoder");
        SstvRx { ctl, frames, view }
    }

    /// Take audio from receiver `rx` (TCI trx, 0 = RX1) of this radio link, receive only;
    /// the link stops the stream of the receiver used before.
    pub fn attach(&self, tci: &TciClient, rx: u32) {
        if let Ok(mut v) = self.view.lock() {
            v.receiver = Some(rx);
        }
        tci.send(Command::AudioStart(self.frames.clone(), rx));
    }

    pub fn send(&self, c: Ctl) {
        let _ = self.ctl.send(c);
    }

    /// Test hook: play a WAV file in as if it came from the radio, in real time.
    pub fn play_file(&self, path: PathBuf) {
        let frames = self.frames.clone();
        std::thread::spawn(move || {
            let Ok(bytes) = std::fs::read(&path) else { return };
            let Ok((rate, audio)) = sstv::wav::read(&bytes) else { return };
            let t0 = Instant::now();
            let n = rate as usize / 50;
            for (i, c) in audio.chunks(n).enumerate() {
                let due = Duration::from_secs_f64(i as f64 * n as f64 / rate as f64);
                if let Some(w) = due.checked_sub(t0.elapsed()) {
                    std::thread::sleep(w);
                }
                if frames.send(AudioFrame { rate, tx: false, samples: c.to_vec(), dropped: 0, at: Instant::now() }).is_err() {
                    return;
                }
            }
        });
    }

    /// A picture is coming in.
    pub fn receiving(&self) -> bool {
        self.view.lock().map(|v| v.current.is_some()).unwrap_or(false)
    }
}

impl Drop for SstvRx {
    fn drop(&mut self) {
        let _ = self.ctl.send(Ctl::Stop);
    }
}

fn worker(frames: Receiver<AudioFrame>, ctl: Receiver<Ctl>, view: Arc<Mutex<View>>, notify: Arc<dyn Fn() + Send + Sync>) {
    let mut dec: Option<Decoder> = None;
    // The audio paced by the local clock: what the radio skipped is filled with silence.
    let mut pacer: Option<Pacer> = None;
    let origin = Instant::now();
    let mut last_frame = Instant::now();
    // Skips filled since the last note in the journal: (times, samples, since).
    let mut skipped = (0usize, 0usize, Instant::now());
    let mut skipped_ever = false;
    let mut fax: Option<FaxDecoder> = None;
    // The last few minutes of signal, always kept, for Ctl::DecodeBuffer.
    let mut rec: Option<Recorder> = None;
    let mut mode: Option<&'static sstv::Mode> = None;
    let mut last_progress = Instant::now();
    // Manual receive: where in the recording it started, when, and the last preview.
    let mut manual: Option<(u64, Instant, Instant)> = None;
    let mut auto_start: Option<f64> = std::env::var("QUICKLOG_SSTV_START").ok().and_then(|v| v.parse().ok());
    // Where the recording was when no picture was last being received (a missed header
    // is looked for only in what came after), and when that was last checked.
    let mut idle_from: u64 = 0;
    let mut auto_last = Instant::now();
    // When a picture coming in was last checked for being a WeFax chart, and how many
    // checks in a row found one.
    let mut chart_last = Instant::now();
    let mut chart_seen = 0;
    loop {
        let mut adjust = None;
        while let Ok(c) = ctl.try_recv() {
            match c {
                // Only the latest position of a dragged slider matters.
                Ctl::Adjust { ppm, shift, nr } => adjust = Some((ppm, shift, nr)),
                Ctl::Stop => return,
                Ctl::Mode(m) => {
                    mode = m;
                    if let Some(d) = &mut dec {
                        d.set_mode(sstv_mode(m));
                    }
                    if let Some(f) = &mut fax {
                        set_fax_mode(f, m);
                    }
                }
                Ctl::LoadRaw(k, png) => load_raw(&view, &notify, k, png),
                Ctl::DecodeBuffer => {
                    if let Some(r) = &rec {
                        if is_fax(mode) {
                            fax_search(r.snapshot(), mode.map(|m| m.lpm()), &view, &notify);
                        } else {
                            search(r.snapshot(), mode, &view, &notify);
                        }
                    }
                }
                Ctl::StartRx if is_fax(mode) => {
                    if let Some(f) = &mut fax {
                        f.start_now(mode.map(|m| m.ioc()).unwrap_or(576));
                        if let Ok(mut v) = view.lock() {
                            v.note = "WeFax receive started by hand: the lines are placed from the phasing if it comes, else from now".into();
                        }
                        notify();
                    }
                }
                Ctl::Abort if fax.as_ref().is_some_and(|f| f.busy()) => {
                    if let Some((p, raw)) = fax.as_mut().and_then(|f| f.finish()) {
                        finished(&view, p, Some(AnyRaw::Fax(raw)));
                    }
                    if let Some(f) = &mut fax {
                        set_fax_mode(f, mode);
                    }
                    set_current(&view, None);
                    notify();
                }
                Ctl::StartRx => {
                    if let Some(r) = &rec {
                        // In Auto, a WeFax chart already coming in is received as one (its
                        // lines would pass for a weak SSTV picture).
                        let (rate, _) = r.step_rate();
                        let chart = if mode.is_none() { r.snapshot_from(r.position().saturating_sub((AUTO_WINDOW_S * rate as f64) as u64)).fax() } else { None };
                        match (chart, fax.as_mut()) {
                            (Some(l), Some(f)) => {
                                start_fax(f, l.lpm);
                                if let Ok(mut v) = view.lock() {
                                    v.note = format!("A WeFax chart at {} lines a minute is coming in: receiving it as WeFax", l.lpm);
                                }
                            }
                            _ => manual = Some(start_manual(r, mode, &view)),
                        }
                        notify();
                    }
                }
                Ctl::Abort if manual.is_some() => {
                    let (from, _, _) = manual.take().unwrap();
                    if let Some(r) = &rec {
                        manual_pass(r.snapshot_from(from), mode, &view, &notify, true);
                    }
                }
                Ctl::Abort => {
                    if let Some(d) = dec.as_mut() {
                        if let Some(p) = d.abort() {
                            let raw = d.take_raw().map(AnyRaw::Sstv);
                            let secs = p.mode.duration_s();
                            if let (Some(f), Some(r)) = (finished(&view, p, raw), &rec) {
                                save_sstv_audio(r, &f, secs + 5.0);
                            }
                        }
                    }
                    set_current(&view, None);
                    notify();
                }
                Ctl::File(path) => {
                    if let Ok(mut v) = view.lock() {
                        v.note.clear();
                    }
                    let n = decode_file(&path, mode, &view);
                    if let Ok(mut v) = view.lock() {
                        let found = std::mem::take(&mut v.note);
                        v.note = match n {
                            Ok(1) if !found.is_empty() => format!("{}: {found}", name(&path)),
                            Ok(0) => format!("No SSTV picture found in {}", name(&path)),
                            Ok(n) => format!("{n} picture(s) from {}", name(&path)),
                            Err(e) => format!("{}: {e}", name(&path)),
                        };
                    }
                    notify();
                }
            }
        }
        if let Some((ppm, shift, nr)) = adjust {
            redraw(&view, ppm, shift, nr);
            notify();
        }
        let f = match frames.recv_timeout(Duration::from_millis(300)) {
            Ok(f) => f,
            Err(RecvTimeoutError::Timeout) => {
                // The audio stopped: what is held is not waited on any longer.
                if last_frame.elapsed().as_secs_f64() > sstv::pace::HOLD_S {
                    if let Some(p) = &mut pacer {
                        p.flush();
                    }
                }
                if let Ok(mut v) = view.lock() {
                    if v.live {
                        v.live = false;
                        notify();
                    }
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if f.rate < 8000 || f.samples.is_empty() {
            continue;
        }
        if dec.as_ref().map(|d| d.audio_rate()) != Some(f.rate) {
            let mut d = Decoder::new(f.rate);
            d.set_mode(sstv_mode(mode));
            let mut fx = FaxDecoder::new(d.rate, d.scale());
            set_fax_mode(&mut fx, mode);
            fax = Some(fx);
            dec = Some(d);
            rec = Some(Recorder::new(f.rate));
            pacer = Some(Pacer::new(f.rate));
        }
        last_frame = Instant::now();
        let d = dec.as_mut().unwrap();
        // Our own transmission is not decoded.
        let mut audio: Vec<f32> = if f.tx { vec![0.0; f.samples.len()] } else { f.samples };
        if f.dropped > 0 {
            // Audio was lost on the way: silence of the same length keeps the timing of a
            // chart or picture coming in.
            let gap = f.dropped.min(f.rate as usize * 10);
            crate::app::journal(&format!("SSTV/WeFax: {} ms of radio audio lost (decoder behind)", gap * 1000 / f.rate as usize));
            audio.splice(0..0, std::iter::repeat_n(0.0, gap));
        }
        let t_frame = Instant::now();
        let rms = (audio.iter().map(|s| s * s).sum::<f32>() / audio.len() as f32).sqrt();
        let level_db = 20.0 * rms.max(1e-6).log10();
        // Decoded a few seconds late, in step with the local clock.
        let (audio, gaps) = pacer.as_mut().unwrap().push(audio, f.at.saturating_duration_since(origin).as_secs_f64());
        if !gaps.is_empty() {
            skipped.0 += gaps.len();
            skipped.1 += gaps.iter().sum::<usize>();
            if !skipped_ever {
                skipped_ever = true;
                crate::app::journal(&format!("SSTV/WeFax: the radio's audio skipped {} ms (filled with silence to keep the timing)", gaps[0] * 1000 / f.rate as usize));
            }
        }
        if skipped.0 > 0 && skipped.2.elapsed() > Duration::from_secs(600) {
            crate::app::journal(&format!("SSTV/WeFax: the radio's audio skipped {} times in {} min, {} ms in all (filled)", skipped.0, skipped.2.elapsed().as_secs() / 60, skipped.1 * 1000 / f.rate as usize));
            skipped = (0, 0, Instant::now());
        }
        if audio.is_empty() {
            // Nothing due yet (the stream was late and is catching up): the decoders see
            // nothing, or they would take their last steps again.
            if let Ok(mut v) = view.lock() {
                let was_live = v.live;
                v.live = true;
                v.rate = f.rate;
                v.level_db = level_db;
                if !was_live {
                    notify();
                }
            }
            continue;
        }
        let mut changed = false;
        // A picture just finished: its recording is saved once this frame is recorded too.
        let mut save_audio: Option<(PathBuf, f64)> = None;
        let sstv_events = d.feed(&audio);
        let fx = fax.as_mut().unwrap();
        for e in fx.feed(d.last_steps()) {
            changed = true;
            match e {
                FaxEvent::StartTone { ioc } => {
                    // A chart beats an SSTV picture that may have been started by its tones.
                    if let Some(p) = d.abort() {
                        let raw = d.take_raw().map(AnyRaw::Sstv);
                        finished(&view, p, raw);
                    }
                    set_current(&view, None);
                    if let Ok(mut v) = view.lock() {
                        v.note = format!("WeFax start tone heard (IOC {ioc}): finding the line rate from the phasing");
                    }
                }
                FaxEvent::Started { mode, phased } => {
                    if let Ok(mut v) = view.lock() {
                        v.note = if phased {
                            format!("{}: lines placed and slant measured from the phasing", mode.name)
                        } else {
                            format!("{}: no phasing heard, so the lines start where the receive did (set the shift by hand afterwards)", mode.name)
                        };
                    }
                }
                FaxEvent::Progress => {
                    // A chart is large: copy it at most once a second.
                    if last_progress.elapsed() > Duration::from_secs(1) || view.lock().map(|v| v.current.is_none()).unwrap_or(false) {
                        last_progress = Instant::now();
                        set_current(&view, fx.picture().cloned());
                    } else {
                        changed = false;
                    }
                }
                FaxEvent::Finished(p, raw) => {
                    if let Ok(mut v) = view.lock() {
                        v.note = format!("{}: {} lines{}", p.mode.name, p.rows, if p.sync_ok > 0.0 { format!(", clock {:+.0} ppm", p.clock_ppm) } else { String::new() });
                    }
                    finished(&view, p, Some(AnyRaw::Fax(raw)));
                    set_current(&view, None);
                    // A rate set for a chart found without its start tone was for that one.
                    set_fax_mode(fx, mode);
                }
            }
        }
        let fax_busy = fx.busy();
        let fax_status = fx.status();
        if let Ok(mut v) = view.lock() {
            changed |= v.fax_status != fax_status || v.fax_busy != fax_busy;
            v.fax_status = fax_status;
            v.fax_busy = fax_busy;
        }
        // While a chart comes in (or WeFax is chosen), SSTV pictures are not started.
        let sstv_on = !fax_busy && !is_fax(mode);
        for e in sstv_events {
            if !sstv_on {
                if d.receiving() {
                    d.abort();
                }
                continue;
            }
            match e {
                Event::Started { .. } => {
                    changed = true;
                    // A header after all: that decode is better than one without.
                    if manual.take().is_some() {
                        if let Ok(mut v) = view.lock() {
                            v.manual = None;
                            v.note = "Header heard: decoding from it".into();
                        }
                    }
                    set_current(&view, d.picture().cloned());
                }
                Event::Progress => {
                    // Copy the picture at most 5 times a second.
                    if last_progress.elapsed() > Duration::from_millis(200) {
                        last_progress = Instant::now();
                        set_current(&view, d.picture().cloned());
                        changed = true;
                    }
                }
                Event::Finished(p) => {
                    let raw = d.take_raw().map(AnyRaw::Sstv);
                    let secs = p.mode.duration_s();
                    if let Some(f) = finished(&view, p, raw) {
                        save_audio = Some((f, secs + 5.0));
                    }
                    set_current(&view, d.picture().cloned());
                    changed = true;
                }
            }
        }
        let r = rec.as_mut().unwrap();
        r.push(d.last_steps(), d.last_z());
        if let Some((f, secs)) = save_audio.take() {
            save_sstv_audio(r, &f, secs);
        }
        // In Auto, an SSTV picture coming in (from a header read in chart content) that is
        // a WeFax chart after all: dropped, and the chart received as WeFax.
        if mode.is_none() && d.receiving() && chart_last.elapsed() >= Duration::from_secs(AUTO_EVERY_S) {
            chart_last = Instant::now();
            let (rate, _) = r.step_rate();
            let window = (AUTO_WINDOW_S * rate as f64) as u64;
            let chart = if r.seconds() >= AUTO_WINDOW_S { r.snapshot_from(r.position() - window).line_rate().filter(|l| l.is_clearly_fax()) } else { None };
            chart_seen = if chart.is_some() { chart_seen + 1 } else { 0 };
            // Twice in a row (a picture's last seconds and the silence after can look
            // like one once).
            if chart_seen >= 2 {
                if let (Some(l), Some(f)) = (chart, fax.as_mut()) {
                    chart_seen = 0;
                    let was = d.picture().map(|p| p.mode.name).unwrap_or("SSTV");
                    d.abort();
                    let _ = d.take_raw();
                    set_current(&view, None);
                    start_fax(f, l.lpm);
                    if let Ok(mut v) = view.lock() {
                        v.note = format!("Not {was} but a WeFax chart at {} lines a minute: receiving it as WeFax", l.lpm);
                    }
                    crate::app::journal(&format!("SSTV/WeFax: {was} dropped, the signal is a WeFax chart ({} LPM, match {:.2})", l.lpm, l.fax));
                    changed = true;
                }
            }
        } else if !d.receiving() {
            chart_last = Instant::now();
            chart_seen = 0;
        }
        // Pictures whose header was missed (too weak, or lost in a fade or interference):
        // every few seconds while nothing is coming in, the last stretch of signal is
        // checked for the sync pulses' line period, and a clear one starts a receive
        // from where the picture began.
        if d.receiving() || manual.is_some() || !sstv_on {
            idle_from = r.position();
        } else {
            let found = view.lock().ok().and_then(|mut v| v.auto_found.take());
            let chart = view.lock().ok().and_then(|mut v| v.auto_fax.take());
            if let (Some(lpm), Some(f)) = (chart.filter(|_| mode.is_none()), fax.as_mut()) {
                start_fax(f, lpm);
                if let Ok(mut v) = view.lock() {
                    v.note = format!("No WeFax start tone heard, but a chart at {lpm} lines a minute is coming in: receiving it");
                }
                changed = true;
            } else if let Some((from, what)) = found {
                let now = Instant::now();
                manual = Some((from.max(idle_from), now, now));
                if let Ok(mut v) = view.lock() {
                    v.manual = Some(0.0);
                    v.manual_done = false;
                    v.note = format!("No header heard, but {what}: receiving it");
                }
                changed = true;
            } else if auto_last.elapsed() >= Duration::from_secs(AUTO_EVERY_S) {
                let (rate, _) = r.step_rate();
                let window = (AUTO_WINDOW_S * rate as f64) as u64;
                let busy = view.lock().map(|v| v.searching || v.auto_checking).unwrap_or(true);
                if !busy && r.position() >= idle_from + window {
                    auto_last = Instant::now();
                    let snap = r.snapshot_from(r.position() - window);
                    // The receive starts well before the window, to catch the lines
                    // already sent (but not before the last picture).
                    let from = r.position().saturating_sub((sstv::record::MAX_S * rate as f64) as u64);
                    auto_check(snap, sstv_mode(mode), from, &view);
                }
            }
        }
        // Test hook: QUICKLOG_SSTV_START=s presses Start once s seconds of audio are in.
        if auto_start.is_some_and(|s| r.seconds() >= s) && manual.is_none() {
            auto_start = None;
            manual = Some(start_manual(r, mode, &view));
        }
        if let Some((from, start, last)) = &mut manual {
            let busy = view.lock().map(|v| v.searching).unwrap_or(true);
            let done = view.lock().map(|v| v.manual_done).unwrap_or(false);
            let secs = start.elapsed().as_secs_f64();
            if done || secs > sstv::record::MAX_S {
                if !done && !busy {
                    manual_pass(r.snapshot_from(*from), mode, &view, &notify, true);
                }
                manual = None;
                if let Ok(mut v) = view.lock() {
                    v.manual = None;
                }
                changed = true;
            } else {
                if !busy && secs >= 5.0 && last.elapsed() >= Duration::from_secs(4) {
                    *last = Instant::now();
                    manual_pass(r.snapshot_from(*from), mode, &view, &notify, false);
                }
                if let Ok(mut v) = view.lock() {
                    changed |= v.manual.is_none_or(|m| secs - m >= 1.0);
                    v.manual = Some(secs);
                }
            }
        }
        if let Ok(mut v) = view.lock() {
            changed |= (r.seconds() - v.buffered_s).abs() >= 1.0;
            v.buffered_s = r.seconds();
            let was_live = v.live;
            v.live = true;
            v.rate = f.rate;
            changed |= !was_live || (v.level_db - level_db).abs() > 1.0;
            v.level_db = level_db;
        }
        if t_frame.elapsed() > Duration::from_millis(500) {
            crate::app::journal(&format!("SSTV/WeFax: decoding one audio frame took {:?}", t_frame.elapsed()));
        }
        if changed {
            notify();
        }
    }
}

/// Decode a recording on its own thread (it takes a second or two): the picture goes to
/// the gallery, what was found to the note.
fn search(rec: Recorder, mode: Option<&'static sstv::Mode>, view: &Arc<Mutex<View>>, notify: &Arc<dyn Fn() + Send + Sync>) {
    if let Ok(mut v) = view.lock() {
        if v.searching {
            return;
        }
        v.searching = true;
        v.note = format!("Looking for a picture in the last {:.0} s…", rec.seconds());
    }
    notify();
    let (view, notify) = (view.clone(), notify.clone());
    std::thread::spawn(move || {
        // In Auto, a WeFax chart is decoded as one.
        if let Some(l) = mode.is_none().then(|| rec.fax()).flatten() {
            let n = fax_charts(&rec, Some(l.lpm), &view);
            if let Ok(mut v) = view.lock() {
                v.searching = false;
                v.note = format!("{n} WeFax chart(s) at {} lines a minute from the last {:.0} s", l.lpm, rec.seconds());
            }
            notify();
            return;
        }
        let note = match rec.decode(mode) {
            Some((p, raw, f)) if f.score >= MIN_SCORE => {
                let note = found_note(&p, &f);
                finished(&view, p, Some(AnyRaw::Sstv(raw)));
                note
            }
            _ => format!("No picture found in the last {:.0} s{}", rec.seconds(), if mode.is_none() { " (choosing the mode may help)" } else { "" }),
        };
        if let Ok(mut v) = view.lock() {
            v.searching = false;
            v.note = note;
        }
        notify();
    });
}

/// How often, and over how much signal, a missed header is looked for, s.
const AUTO_EVERY_S: u64 = 10;
const AUTO_WINDOW_S: f64 = 25.0;
/// Line-period match needed to start a receive by itself (noise alone stays under 0.06
/// over 25 s; a Scottie 1 picture gives 0.2 at about -5 dB SNR in 2500 Hz).
const AUTO_SCORE: f32 = 0.2;

/// Look for a picture's line period in `rec` on its own thread; a clear one is handed
/// back through `auto_found`. In Auto, a WeFax chart (whose start tone was not heard) is
/// handed back through `auto_fax` instead.
fn auto_check(rec: Recorder, mode: Option<&'static sstv::Mode>, from: u64, view: &Arc<Mutex<View>>) {
    if let Ok(mut v) = view.lock() {
        v.auto_checking = true;
    }
    let view = view.clone();
    std::thread::spawn(move || {
        let chart = if mode.is_none() { rec.fax() } else { None };
        let got = if chart.is_some() { None } else { rec.decode(mode).filter(|g| g.2.score >= AUTO_SCORE && g.0.rows >= 20) };
        let Ok(mut v) = view.lock() else { return };
        v.auto_checking = false;
        v.auto_fax = chart.map(|l| l.lpm);
        if let Some((p, _, f)) = got {
            v.auto_found = Some((from, format!("{} found from its line period (match {:.2})", p.mode.name, f.score)));
        }
    });
}

fn start_manual(r: &Recorder, mode: Option<&'static sstv::Mode>, view: &Arc<Mutex<View>>) -> (u64, Instant, Instant) {
    if let Ok(mut v) = view.lock() {
        v.manual = Some(0.0);
        v.manual_done = false;
        v.note = match mode {
            Some(m) => format!("Receiving {} from now, without a header", m.name),
            None => "Receiving from now, without a header; the mode is found once a few lines are in".into(),
        };
    }
    let now = Instant::now();
    (r.position(), now, now)
}

/// Decode a manual receive so far on its own thread: shown as the picture coming in, or
/// (when it is complete, or `last`) saved to the gallery.
fn manual_pass(rec: Recorder, mode: Option<&'static sstv::Mode>, view: &Arc<Mutex<View>>, notify: &Arc<dyn Fn() + Send + Sync>, last: bool) {
    if let Ok(mut v) = view.lock() {
        v.searching = true;
        if last {
            v.manual = None;
        }
    }
    notify();
    let (view, notify) = (view.clone(), notify.clone());
    std::thread::spawn(move || {
        let got = rec.decode(mode).filter(|g| g.2.score >= MIN_SCORE);
        let secs = rec.seconds();
        let mut save = None;
        let Ok(mut v) = view.lock() else { return };
        v.searching = false;
        match got {
            Some((p, raw, f)) if last || !p.cut_short => {
                v.note = found_note(&p, &f);
                v.manual_done = true;
                v.current = None;
                v.version += 1;
                save = Some((p, raw));
            }
            Some((p, _, f)) => {
                v.note = format!("Receiving without a header: {} so far, match {:.2}", p.mode.name, f.score);
                v.current = Some(Arc::new(p));
                v.version += 1;
            }
            None if last => {
                v.note = format!("No picture found in the {secs:.0} s received{}", if mode.is_none() { " (choosing the mode may help)" } else { "" });
                v.current = None;
                v.version += 1;
            }
            None => v.note = format!("Receiving without a header: no picture found yet ({secs:.0} s)"),
        }
        drop(v);
        if let Some((p, raw)) = save {
            let secs = rec.seconds().min(p.mode.duration_s() + 60.0);
            if let Some(f) = finished(&view, p, Some(AnyRaw::Sstv(raw))) {
                save_sstv_audio(&rec, &f, secs);
            }
        }
        notify();
    });
}

/// The mode to give the SSTV decoder (none when WeFax is chosen).
fn sstv_mode(m: Option<&'static sstv::Mode>) -> Option<&'static sstv::Mode> {
    m.filter(|m| !m.is_fax())
}

fn is_fax(m: Option<&'static sstv::Mode>) -> bool {
    m.is_some_and(|m| m.is_fax())
}

/// Receive a WeFax chart from now at `lpm` (found from its line rate, no start tone
/// heard); the phasing is still used if it comes. Auto's rate comes back when it ends.
fn start_fax(f: &mut FaxDecoder, lpm: u32) {
    f.set_lpm(Some(lpm));
    f.start_now(576);
}

/// WeFax listens for start tones in Auto and in its own modes (at that line rate).
fn set_fax_mode(f: &mut FaxDecoder, m: Option<&'static sstv::Mode>) {
    match m {
        None => {
            f.listen = true;
            f.set_lpm(None);
        }
        Some(m) if m.is_fax() => {
            f.listen = true;
            f.set_lpm(Some(m.lpm()));
        }
        Some(_) => f.listen = false,
    }
}

/// Look for WeFax charts in the last few minutes, on their own thread.
fn fax_search(rec: Recorder, lpm: Option<u32>, view: &Arc<Mutex<View>>, notify: &Arc<dyn Fn() + Send + Sync>) {
    if let Ok(mut v) = view.lock() {
        if v.searching {
            return;
        }
        v.searching = true;
        v.note = format!("Looking for a WeFax chart in the last {:.0} s…", rec.seconds());
    }
    notify();
    let (view, notify) = (view.clone(), notify.clone());
    std::thread::spawn(move || {
        let n = fax_charts(&rec, lpm, &view);
        if let Ok(mut v) = view.lock() {
            v.searching = false;
            v.note = if n == 0 { format!("No WeFax chart in the last {:.0} s", rec.seconds()) } else { format!("{n} WeFax chart(s) from the last {:.0} s", rec.seconds()) };
        }
        notify();
    });
}

/// Decode the WeFax charts in `rec` (from its start if no start tone) into the gallery.
fn fax_charts(rec: &Recorder, lpm: Option<u32>, view: &Arc<Mutex<View>>) -> usize {
    let (rate, scale) = rec.step_rate();
    let got = sstv::wefax::decode_steps(rec.steps(), rate, scale, lpm, true);
    let n = got.len();
    for (p, raw) in got {
        finished(view, p, Some(AnyRaw::Fax(raw)));
    }
    n
}

/// Weakest line-period match taken as a picture (noise alone scores about 0.03).
const MIN_SCORE: f32 = 0.08;

fn found_note(p: &Picture, f: &sstv::record::Found) -> String {
    format!(
        "Found {} without a header: {}/{} rows, {:+.0} Hz, {:+.0} ppm, match {:.2}",
        p.mode.name, p.rows, p.height, f.offset_hz, p.clock_ppm, f.score
    )
}

fn name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn set_current(view: &Arc<Mutex<View>>, p: Option<Picture>) {
    if let Ok(mut v) = view.lock() {
        v.current = p.map(Arc::new);
        v.version += 1;
    }
}

/// Redraw the newest picture with a hand-set slant, shift and smoothing, and save it again.
fn redraw(view: &Arc<Mutex<View>>, ppm: f64, shift: f64, nr: f32) {
    let Some((old, raw)) = view.lock().ok().and_then(|v| v.raw.clone()) else { return };
    let pic = raw.render(ppm, shift, nr);
    let Ok(mut v) = view.lock() else { return };
    let Some(i) = v.gallery.iter().position(|g| key(g) == old) else { return };
    let g = &v.gallery[i];
    if let Some(f) = &g.file {
        let _ = write_png(&pic, f);
    }
    if let Some(f) = &g.file {
        save_adj(f, (ppm, shift, nr));
    }
    let new = Arc::new(Received { pic: Arc::new(pic), when: g.when, file: g.file.clone(), rx: g.rx });
    let nk = key(&new);
    v.gallery[i] = new;
    v.raw = Some((nk, raw));
    v.raw_adj = Some((ppm, shift, nr));
    v.replaced = Some((old, nk));
    v.gallery_version += 1;
}

/// Save a picture finished from the radio's audio (labelled with its receiver) and put
/// it at the front of the gallery.
fn finished(view: &Arc<Mutex<View>>, p: Picture, raw: Option<AnyRaw>) -> Option<PathBuf> {
    let rx = view.lock().ok().and_then(|v| v.receiver);
    finished_from(view, p, raw, rx)
}

/// Save a finished picture (from receiver `rx`, None: from a file) and put it at the
/// front of the gallery.
fn finished_from(view: &Arc<Mutex<View>>, p: Picture, raw: Option<AnyRaw>, rx: Option<u32>) -> Option<PathBuf> {
    if p.rows < MIN_ROWS.min(p.height) {
        return None;
    }
    let p = match (&raw, view.lock().map(|v| v.no_smoothing).unwrap_or(false)) {
        (Some(AnyRaw::Sstv(r)), true) => r.render(0.0, 0.0, 0.0),
        _ => p,
    };
    let when = chrono::Utc::now();
    let file = save(&p, when, rx).ok();
    if let (Some(AnyRaw::Fax(r)), Some(f)) = (&raw, &file) {
        save_fax_raw(r, f);
    }
    if let Ok(mut v) = view.lock() {
        let r = Arc::new(Received { pic: Arc::new(p), when, file: file.clone(), rx });
        v.raw = raw.map(|raw| (key(&r), Arc::new(raw)));
        v.raw_adj = None;
        v.gallery.insert(0, r);
        v.gallery.truncate(KEEP);
        v.gallery_version += 1;
    }
    file
}

/// A picture's recording beside it (`raw/<name>.wav`, the newest few), so one that came
/// out badly can be decoded again (Open WAV) or looked into.
fn save_sstv_audio(rec: &Recorder, png: &std::path::Path, secs: f64) {
    let dir = folder().join("raw");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Some(stem) = png.file_stem() else { return };
    let (rate, audio) = rec.audio(secs);
    let _ = std::fs::write(dir.join(stem).with_extension("wav"), sstv::wav::write(rate, &audio));
    prune_raw(&dir, "wav");
}

/// The saved recording beside a picture, if there is one (`raw/<name>.wav` for SSTV,
/// `.faxraw` for WeFax).
pub fn raw_file(png: &std::path::Path) -> Option<PathBuf> {
    let stem = png.file_stem()?;
    let dir = folder().join("raw");
    ["faxraw", "wav"].iter().map(|x| dir.join(stem).with_extension(x)).find(|p| p.exists())
}

/// Read a saved picture's recording on its own thread, so it can be redrawn (slant,
/// shift, smoothing) like the picture just received.
fn load_raw(view: &Arc<Mutex<View>>, notify: &Arc<dyn Fn() + Send + Sync>, k: usize, png: PathBuf) {
    let Some(file) = raw_file(&png) else { return };
    if let Ok(mut v) = view.lock() {
        v.loading_raw = Some(k);
    }
    let (view, notify) = (view.clone(), notify.clone());
    std::thread::spawn(move || {
        let raw = read_raw(&file);
        if let Ok(mut v) = view.lock() {
            v.loading_raw = None;
            match raw {
                Some(r) if v.gallery.iter().any(|g| key(g) == k) => {
                    v.raw = Some((k, Arc::new(r)));
                    v.raw_adj = read_adj(&png);
                }
                Some(_) => {}
                None => v.note = format!("Could not decode the recording {}", name(&file)),
            }
        }
        notify();
    });
}

/// Where a picture's hand-set slant, shift and smoothing are kept (`raw/<name>.adj`).
fn adj_file(png: &std::path::Path) -> Option<PathBuf> {
    Some(folder().join("raw").join(png.file_stem()?).with_extension("adj"))
}

/// Keep a picture's hand-set slant (ppm), shift (pixels) and smoothing, so they are
/// there again when it is next opened.
fn save_adj(png: &std::path::Path, (ppm, shift, nr): (f64, f64, f32)) {
    let Some(f) = adj_file(png) else { return };
    let _ = std::fs::create_dir_all(folder().join("raw"));
    if let Err(e) = std::fs::write(&f, format!("{ppm} {shift} {nr}\n")) {
        crate::app::journal(&format!("SSTV: could not save {}: {e}", f.display()));
    }
}

fn read_adj(png: &std::path::Path) -> Option<(f64, f64, f32)> {
    let s = std::fs::read_to_string(adj_file(png)?).ok()?;
    let mut it = s.split_whitespace();
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

fn read_raw(file: &std::path::Path) -> Option<AnyRaw> {
    let bytes = std::fs::read(file).ok()?;
    if file.extension().is_some_and(|x| x == "faxraw") {
        return FaxRaw::from_bytes(&bytes).map(AnyRaw::Fax);
    }
    let (rate, audio) = sstv::wav::read(&bytes).ok()?;
    let mut d = Decoder::new(rate);
    let mut best: Option<(usize, sstv::decode::Raw)> = None;
    let tail = vec![0.0; rate as usize * 2];
    for c in audio.chunks(4096).chain(std::iter::once(&tail[..])) {
        for e in d.feed(c) {
            if let Event::Finished(p) = e {
                if let Some(r) = d.take_raw() {
                    if best.as_ref().is_none_or(|b| p.rows > b.0) {
                        best = Some((p.rows, r));
                    }
                }
            }
        }
    }
    if let Some(p) = d.abort() {
        if let Some(r) = d.take_raw() {
            if best.as_ref().is_none_or(|b| p.rows > b.0) {
                best = Some((p.rows, r));
            }
        }
    }
    if let Some((_, r)) = best {
        return Some(AnyRaw::Sstv(r));
    }
    // The header was missed (the picture was found from its line period).
    let mut rec = Recorder::new(rate);
    rec.feed(&audio);
    rec.decode(None).filter(|g| g.2.score >= MIN_SCORE).map(|g| AnyRaw::Sstv(g.1))
}

/// Keep the newest few files of one kind in `raw/`.
fn prune_raw(dir: &std::path::Path, ext: &str) {
    // A chart's levels are kept a good while (a day of charts), so one that came out
    // badly can still be looked into when it is noticed later.
    const KEEP_RAW: usize = 24;
    let mut old: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == ext)).collect())
        .unwrap_or_default();
    old.sort();
    let n = old.len().saturating_sub(KEEP_RAW);
    for p in &old[..n] {
        let _ = std::fs::remove_file(p);
    }
}

/// A chart's levels and timing beside it (in `raw/`, the newest few), so one that came
/// out badly can be looked into.
fn save_fax_raw(r: &FaxRaw, png: &std::path::Path) {
    let dir = folder().join("raw");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Some(stem) = png.file_stem() else { return };
    let _ = std::fs::write(dir.join(stem).with_extension("faxraw"), r.to_bytes());
    prune_raw(&dir, "faxraw");
}

fn save(p: &Picture, when: chrono::DateTime<chrono::Utc>, rx: Option<u32>) -> anyhow::Result<PathBuf> {
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    // 20261207_150000Z_RX2_S1.png (no receiver: decoded from a file)
    let rx = rx.map(|n| format!("_RX{}", n + 1)).unwrap_or_default();
    let path = dir.join(format!("{}{rx}_{}.png", when.format("%Y%m%d_%H%M%SZ"), p.mode.short));
    write_png(p, &path)?;
    Ok(path)
}

pub(crate) fn write_png(p: &Picture, path: &std::path::Path) -> anyhow::Result<()> {
    let f = std::fs::File::create(path)?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), p.width as u32, p.height as u32);
    e.set_color(if p.grey { png::ColorType::Grayscale } else { png::ColorType::Rgb });
    e.set_depth(png::BitDepth::Eight);
    // Rows not received stay black.
    e.write_header()?.write_image_data(&p.px)?;
    Ok(())
}

fn decode_file(path: &std::path::Path, mode: Option<&'static sstv::Mode>, view: &Arc<Mutex<View>>) -> anyhow::Result<usize> {
    let bytes = std::fs::read(path)?;
    let (rate, audio) = sstv::wav::read(&bytes).map_err(anyhow::Error::msg)?;
    if rate < 8000 {
        anyhow::bail!("sample rate {rate} Hz is too low");
    }
    if is_fax(mode) {
        let got = sstv::wefax::decode_audio(&audio, rate, mode.map(|m| m.lpm()), true);
        let n = got.len();
        for (p, raw) in got {
            finished_from(view, p, Some(AnyRaw::Fax(raw)), None);
        }
        return Ok(n);
    }
    let mut d = Decoder::new(rate);
    d.set_mode(mode);
    let mut n = 0;
    let tail = vec![0.0; rate as usize * 2];
    for c in audio.chunks(4096).chain(std::iter::once(&tail[..])) {
        for e in d.feed(c) {
            if let Event::Finished(p) = e {
                n += 1;
                let raw = d.take_raw().map(AnyRaw::Sstv);
                finished_from(view, p, raw, None);
            }
        }
    }
    if let Some(p) = d.abort() {
        n += 1;
        let raw = d.take_raw().map(AnyRaw::Sstv);
        finished_from(view, p, raw, None);
    }
    if n == 0 && mode.is_none() {
        // WeFax charts, from their start tones.
        for (p, raw) in sstv::wefax::decode_audio(&audio, rate, None, false) {
            finished_from(view, p, Some(AnyRaw::Fax(raw)), None);
            n += 1;
        }
    }
    if n == 0 {
        // No header heard: look for the line period over the whole file.
        let mut rec = Recorder::new(rate);
        rec.feed(&audio[audio.len().saturating_sub((sstv::record::MAX_S * rate as f64) as usize)..]);
        // In Auto, a WeFax chart without its start tone.
        if let Some(l) = mode.is_none().then(|| rec.fax()).flatten() {
            for (p, raw) in sstv::wefax::decode_audio(&audio, rate, Some(l.lpm), true) {
                finished_from(view, p, Some(AnyRaw::Fax(raw)), None);
                n += 1;
            }
            return Ok(n);
        }
        if let Some((p, raw, f)) = rec.decode(mode).filter(|g| g.2.score >= MIN_SCORE) {
            if let Ok(mut v) = view.lock() {
                v.note = found_note(&p, &f);
            }
            finished_from(view, p, Some(AnyRaw::Sstv(raw)), None);
            n = 1;
        }
    }
    Ok(n)
}

/// The newest saved pictures, for the gallery after a restart.
fn load_saved() -> Vec<Arc<Received>> {
    let Ok(rd) = std::fs::read_dir(folder()) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    files.sort();
    files.reverse();
    files.truncate(KEEP);
    files.into_iter().filter_map(|f| load_png(&f)).collect()
}

pub(crate) fn load_png(path: &std::path::Path) -> Option<Arc<Received>> {
    let stem = path.file_stem()?.to_string_lossy().to_string();
    // 20261205_051200Z_S1, or with the receiver: 20261205_051200Z_RX2_S1
    let (stamp, mode) = stem.rsplit_once('_')?;
    let mode = sstv::modes::by_name(mode)?;
    let (stamp, rx) = match stamp.rsplit_once("_RX").map(|(s, n)| (s, n.parse::<u32>())) {
        Some((s, Ok(n))) if n >= 1 => (s, Some(n - 1)),
        _ => (stamp, None),
    };
    let when = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d_%H%M%SZ").ok()?.and_utc();
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let mut p = Picture::new(mode);
    if mode.is_fax() {
        // A chart is as long as it was sent.
        p.height = info.height as usize;
    }
    if info.bit_depth != png::BitDepth::Eight || info.width as usize != p.width || info.height as usize != p.height {
        return None;
    }
    let n = p.width * p.height;
    buf.truncate(n * info.color_type.samples());
    p.px = match info.color_type {
        png::ColorType::Grayscale if p.grey => buf,
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g; 3]).collect(),
        // Charts saved before they were kept grey: grey again if they are.
        png::ColorType::Rgb if p.grey && buf.chunks_exact(3).all(|c| c[0] == c[1] && c[1] == c[2]) => buf.chunks_exact(3).map(|c| c[0]).collect(),
        png::ColorType::Rgb => {
            p.grey = false;
            buf
        }
        _ => return None,
    };
    p.rows = p.height;
    Some(Arc::new(Received { pic: Arc::new(p), when, file: Some(path.to_path_buf()), rx }))
}

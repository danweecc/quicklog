//! CW decoder worker. Reads one receiver's I/Q over TCI (receive only: the sample rate is
//! whatever ExpertSDR is set to), keeps a spectrum around the VFO, picks the signal to
//! copy and decodes it on its own thread.

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use cwdecode::decoder::{Decoder, Mode};
use cwdecode::lexicon::Lexicon;
use cwdecode::dsp::C32;
use cwdecode::present::Shown;
use cwdecode::spectrum::Spectrum;
use radio::tci::{Command, IqFrame, TciClient};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The spectrum strip covers the VFO ± this, Hz.
pub const STRIP_HZ: f64 = 1500.0;
/// Following the VFO, the strongest signal within ± this is copied.
const FOLLOW_SPAN_HZ: f32 = 150.0;
/// A picked signal is held within ± this (drift, AFC).
const LOCK_SPAN_HZ: f32 = 30.0;

#[derive(Clone, Default)]
pub struct View {
    /// I/Q is arriving.
    pub live: bool,
    pub rate: u32,
    /// The VFO is outside the I/Q stream's span (the panorama centre ± half the rate), so
    /// there is nothing to decode there.
    pub out_of_span: bool,
    /// The panorama centre (DDS) the I/Q stream is centred on, Hz.
    pub dds_hz: u64,
    /// dB above the noise floor, evenly spaced from VFO − STRIP_HZ to VFO + STRIP_HZ.
    pub strip: Vec<f32>,
    /// The VFO the strip is centred on, Hz.
    pub vfo_hz: u64,
    /// The signal being copied, Hz.
    pub target_hz: Option<f64>,
    /// A signal was picked by clicking (else the decoder follows the VFO).
    pub locked: bool,
    /// A signal stands out from the noise around it (or did a moment ago).
    pub signal: bool,
    pub wpm: f32,
    pub snr_db: f32,
    /// Earlier lines (one per signal copied), then the current one; each character with
    /// its confidence and whether it was keyed while we were transmitting. Not yet spaced
    /// into words (the panel does that, knowing the calls in the log).
    pub lines: Vec<Vec<(char, Shown)>>,
    /// The last line is still coming in.
    pub open: bool,
}

pub enum Ctl {
    Radio { vfo: u64, dds: u64 },
    /// Copy the signal nearest this frequency (Hz) and stay with it.
    Lock(f64),
    /// Copy whatever is strongest near the VFO.
    Follow,
    Clear,
    /// Another receiver's I/Q from here on: start afresh (spectrum, signal, lock).
    Restart,
    Stop,
}

/// How the decoder reads (from the settings; the worker applies them as it goes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opts {
    pub mode: Mode,
    pub hand_sent: bool,
    pub dim: f32,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { mode: Mode::Fused, hand_sent: false, dim: 0.5 }
    }
}

pub struct CwRx {
    ctl: Sender<Ctl>,
    frames: Sender<IqFrame>,
    pub view: Arc<Mutex<View>>,
    /// Guess dits and dahs lost in fades (the setting; the worker reads it as it goes).
    pub guess: Arc<AtomicBool>,
    /// Skip the I/Q while set (an SSTV picture is coming in), to save CPU.
    pub paused: Arc<AtomicBool>,
    pub opts: Arc<Mutex<Opts>>,
}

impl CwRx {
    /// Start decoding receiver `rx`'s I/Q (TCI trx, 0 = RX1).
    pub fn start(tci: &TciClient, rx: u32, notify: Arc<dyn Fn() + Send + Sync>) -> CwRx {
        let (ftx, frx) = bounded::<IqFrame>(64);
        tci.send(Command::IqStart(ftx.clone(), rx));
        let (ctl, crx) = unbounded();
        let view = Arc::new(Mutex::new(View::default()));
        let v = view.clone();
        let guess = Arc::new(AtomicBool::new(false));
        let g = guess.clone();
        let paused = Arc::new(AtomicBool::new(false));
        let p = paused.clone();
        let opts = Arc::new(Mutex::new(Opts::default()));
        let o = opts.clone();
        std::thread::Builder::new()
            .name("cw-decoder".into())
            .spawn(move || worker(frx, crx, v, g, p, o, notify))
            .expect("spawn cw decoder");
        CwRx { ctl, frames: ftx, view, guess, paused, opts }
    }

    /// Decode receiver `rx`'s I/Q from now on (the radio link stops the old stream).
    pub fn listen(&self, tci: &TciClient, rx: u32) {
        self.send(Ctl::Restart);
        tci.send(Command::IqStart(self.frames.clone(), rx));
    }

    pub fn send(&self, c: Ctl) {
        let _ = self.ctl.send(c);
    }

    pub fn snapshot(&self) -> View {
        self.view.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl Drop for CwRx {
    fn drop(&mut self) {
        let _ = self.ctl.send(Ctl::Stop);
    }
}

struct Chain {
    rate: u32,
    fast: Spectrum,
    slow: Spectrum,
    dec: Option<Decoder>,
}

/// The word dictionary: QSO words and the Super Check Partial calls (if downloaded).
fn lexicon() -> Arc<Lexicon> {
    let calls = std::fs::read_to_string(crate::scp::path()).unwrap_or_default();
    Arc::new(Lexicon::new(calls.lines()))
}

#[allow(clippy::too_many_arguments)]
fn worker(frames: Receiver<IqFrame>, ctl: Receiver<Ctl>, view: Arc<Mutex<View>>, guess: Arc<AtomicBool>, paused: Arc<AtomicBool>, opts: Arc<Mutex<Opts>>, notify: Arc<dyn Fn() + Send + Sync>) {
    let lex = lexicon();
    let (mut vfo, mut dds) = (0u64, 0u64);
    let mut locked: Option<f64> = None;
    let mut target: Option<f64> = None;
    let mut chain: Option<Chain> = None;
    let mut history: Vec<Vec<(char, Shown)>> = Vec::new();
    let mut since_pick = 0usize;
    // A retune or a click on the strip: start afresh on the next pick, even if the new
    // signal is close to the old one (it is likely another station at another speed).
    let mut retarget = false;
    let mut last_view = Instant::now();
    let mut skip_until = Instant::now();
    loop {
        while let Ok(c) = ctl.try_recv() {
            match c {
                Ctl::Stop => return,
                Ctl::Radio { vfo: v, dds: d } => {
                    if locked.is_none() && vfo != 0 && (v as f64 - vfo as f64).abs() > 20.0 {
                        retarget = true;
                        since_pick = usize::MAX / 2;
                    }
                    vfo = v;
                    dds = d;
                }
                Ctl::Lock(hz) => {
                    locked = Some(hz);
                    retarget = true;
                    since_pick = usize::MAX / 2;
                }
                Ctl::Follow => {
                    locked = None;
                    since_pick = usize::MAX / 2;
                }
                Ctl::Restart => {
                    chain = None;
                    target = None;
                    locked = None;
                    (vfo, dds) = (0, 0);
                    // Frames of the old receiver, queued or still on their way.
                    while frames.try_recv().is_ok() {}
                    skip_until = Instant::now() + Duration::from_millis(300);
                    if let Ok(mut v) = view.lock() {
                        v.live = false;
                        v.strip.clear();
                    }
                }
                Ctl::Clear => {
                    history.clear();
                    if let Some(c) = &mut chain {
                        c.dec = None;
                    }
                    target = None;
                }
            }
        }
        let f = match frames.recv_timeout(Duration::from_millis(300)) {
            Ok(f) => f,
            Err(RecvTimeoutError::Timeout) => {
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
        if paused.load(Ordering::Relaxed) || Instant::now() < skip_until {
            continue;
        }
        if f.rate < 1000 || f.rate % 1000 != 0 {
            continue;
        }
        if chain.as_ref().map(|c| c.rate) != Some(f.rate) {
            // About 12 Hz bins at any rate, so neighbouring stations show apart.
            let size = ((f.rate / 12) as usize).next_power_of_two();
            chain = Some(Chain { rate: f.rate, fast: Spectrum::new(size, f.rate), slow: Spectrum::new(size, f.rate), dec: None });
            target = None;
        }
        let ch = chain.as_mut().unwrap();
        let iq: Vec<C32> = f.iq.chunks_exact(2).map(|p| C32::new(p[0], p[1])).collect();
        ch.fast.push(&iq, 0.35);
        ch.slow.push(&iq, 0.04);
        if vfo == 0 || dds == 0 {
            continue;
        }
        let half = ch.rate as f64 / 2.0;
        let vfo_off = vfo as f64 - dds as f64;
        let outside = vfo_off.abs() > half - STRIP_HZ;
        if let Ok(mut v) = view.lock() {
            // I/Q is arriving even when the VFO is outside its span: say which it is.
            if !v.live || v.out_of_span != outside || v.dds_hz != dds || v.rate != ch.rate {
                v.live = true;
                v.out_of_span = outside;
                v.dds_hz = dds;
                v.rate = ch.rate;
                if outside {
                    v.strip.clear();
                }
                notify();
            }
        }
        if outside {
            // VFO outside the panorama's I/Q span.
            continue;
        }

        // (Re)pick the signal four times a second; not while we transmit (our own signal
        // would be picked) unless there is nothing to copy yet.
        since_pick += iq.len();
        if since_pick >= ch.rate as usize / 4 && !(f.tx && target.is_some()) {
            since_pick = 0;
            let (centre, span) = match locked {
                Some(hz) => (hz - dds as f64, LOCK_SPAN_HZ),
                None => (vfo_off, FOLLOW_SPAN_HZ),
            };
            let floor = noise_floor(&ch.slow, vfo_off);
            let peak = ch.slow.peak_near(centre as f32, span) as f64;
            let strong = ch.slow.power[ch.slow.bin_of(peak as f32)] > 4.0 * floor;
            let pick = if strong || locked.is_some() { dds as f64 + if strong { peak } else { centre } } else { dds as f64 + centre };
            let fresh = std::mem::take(&mut retarget);
            match target {
                Some(t) if !fresh && (pick - t).abs() <= 40.0 => {
                    // Same signal: follow its drift.
                    if (pick - t).abs() > 2.0 {
                        target = Some(pick);
                        if let Some(d) = &mut ch.dec {
                            d.set_freq(pick - dds as f64);
                        }
                    }
                }
                _ => {
                    // A different signal: start a new line.
                    if let Some(mut d) = ch.dec.take() {
                        d.finish();
                        let line = d.text_shown(200);
                        if line.iter().any(|(c, _)| *c != ' ') {
                            history.push(line);
                            if history.len() > 3 {
                                history.remove(0);
                            }
                        }
                    }
                    target = Some(pick);
                    let mut d = Decoder::new(ch.rate, pick - dds as f64, Default::default());
                    d.set_lexicon(Some(lex.clone()));
                    ch.dec = Some(d);
                }
            }
        }
        if let (Some(d), Some(t)) = (&mut ch.dec, target) {
            // The stream is centred on the DDS, which can move between picks.
            d.set_freq(t - dds as f64);
            d.set_tx(f.tx);
            d.set_guess(guess.load(Ordering::Relaxed));
            let o = opts.lock().map(|o| *o).unwrap_or_default();
            d.set_mode(o.mode);
            if d.hand_sent() != o.hand_sent {
                d.set_hand_sent(o.hand_sent);
            }
            d.dim_below = o.dim;
            d.process(&iq);
        }

        if last_view.elapsed() >= Duration::from_millis(100) {
            last_view = Instant::now();
            let floor = noise_floor(&ch.fast, vfo_off);
            let n = 300;
            let strip: Vec<f32> = (0..n)
                .map(|i| {
                    let hz = vfo_off - STRIP_HZ + 2.0 * STRIP_HZ * i as f64 / (n - 1) as f64;
                    let p = ch.fast.power[ch.fast.bin_of(hz as f32)];
                    10.0 * (p / floor).max(1e-3).log10()
                })
                .collect();
            if let Ok(mut v) = view.lock() {
                v.live = true;
                v.rate = ch.rate;
                v.strip = strip;
                v.vfo_hz = vfo;
                v.target_hz = target;
                v.locked = locked.is_some();
                v.signal = ch.dec.as_ref().is_some_and(|d| d.signal());
                if let Some(d) = &ch.dec {
                    v.wpm = d.wpm();
                    v.snr_db = d.snr_db();
                    let mut lines = history.clone();
                    lines.push(d.text_shown(200));
                    v.lines = lines;
                    v.open = true;
                } else {
                    v.lines = history.clone();
                    v.open = false;
                }
            }
            notify();
        }
    }
}

/// Median power over the strip around the VFO (the noise floor there).
fn noise_floor(sp: &Spectrum, vfo_off: f64) -> f32 {
    let lo = sp.bin_of((vfo_off - STRIP_HZ) as f32);
    let hi = sp.bin_of((vfo_off + STRIP_HZ) as f32);
    let mut v: Vec<f32> = sp.power[lo..=hi.max(lo)].to_vec();
    v.sort_unstable_by(|a, b| a.total_cmp(b));
    v.get(v.len() / 2).copied().unwrap_or(1.0).max(1e-20)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_signal_at_the_vfo() {
        // Two stations: the one 60 Hz from the VFO is copied, the louder one 600 Hz away isn't.
        let rate = 48000;
        let mut a = cwdecode::gen::Signal::new("cq de 9v1zv 9v1zv k", 24.0, 160.0);
        a.amp = 1.0;
        let mut b = cwdecode::gen::Signal::new("test dl1abc dl1abc", 30.0, 700.0);
        b.amp = 3.0;
        let iq = cwdecode::gen::render(&[a, b], rate, 6.0, 3);
        for mode in [Mode::Classic, Mode::Neural, Mode::Fused] {
            let (ftx, frx) = bounded(100000);
            let (ctl, crx) = unbounded();
            let view = Arc::new(Mutex::new(View::default()));
            ctl.send(Ctl::Radio { vfo: 14_035_100, dds: 14_035_000 }).unwrap();
            for chunk in iq.chunks(2048) {
                let flat: Vec<f32> = chunk.iter().flat_map(|c| [c.re, c.im]).collect();
                ftx.send(IqFrame { rate, tx: false, iq: flat }).unwrap();
            }
            drop(ftx);
            let opts = Arc::new(Mutex::new(Opts { mode, ..Default::default() }));
            worker(frx, crx, view.clone(), Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)), opts, Arc::new(|| {}));
            let v = view.lock().unwrap().clone();
            let text: String = v.lines.last().unwrap().iter().map(|(c, _)| *c).collect();
            assert!(text.contains("9v1zv"), "{mode:?}: {text:?}");
            assert!((v.target_hz.unwrap() - 14_035_160.0).abs() < 15.0, "{:?}", v.target_hz);
            assert!((v.wpm - 24.0).abs() < 4.0, "{}", v.wpm);
        }
    }

    #[test]
    fn says_when_the_vfo_is_outside_the_iq_span() {
        // 48 kHz I/Q covers the panorama centre ± 24 kHz: a VFO 34 kHz away is outside it,
        // which is not the same as no I/Q at all.
        let (ftx, frx) = bounded(100);
        let (ctl, crx) = unbounded();
        let view = Arc::new(Mutex::new(View::default()));
        ctl.send(Ctl::Radio { vfo: 21_023_000, dds: 21_057_000 }).unwrap();
        for _ in 0..10 {
            ftx.send(IqFrame { rate: 48000, tx: false, iq: vec![0.0; 4096] }).unwrap();
        }
        drop(ftx);
        worker(frx, crx, view.clone(), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Default::default(), Arc::new(|| {}));
        let v = view.lock().unwrap().clone();
        assert!(v.live && v.out_of_span, "live {} out_of_span {}", v.live, v.out_of_span);
        assert_eq!(v.dds_hz, 21_057_000);
    }
}

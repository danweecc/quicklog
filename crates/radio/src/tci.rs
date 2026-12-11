//! TCI client (Transceiver Control Interface, Expert Electronics).
//!
//! Runs on its own thread, connects automatically, and keeps retrying in the background
//! when ExpertSDR isn't running yet. Rig control and the CW keyer share the one link, so
//! CW macros work the moment the radio connects, with no separate "connect keyer" step.

use crate::RadioState;
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tungstenite::{client, Message, WebSocket};

/// Commands the UI can send.
#[derive(Clone, Debug)]
pub enum Command {
    SetFreq(u64),
    /// Move receiver 0's panorama centre (DDS) here, Hz. Receive-side only: the I/Q stream
    /// is centred on it.
    SetDds(u64),
    SetMode(String),
    Ptt(bool),
    Tune(bool),
    /// Send CW text (macros already expanded).
    SendCw(String),
    StopCw,
    SetCwSpeed(u32),
    /// Show a spot on the panorama: call, mode, Hz, ARGB colour.
    Spot { call: String, mode: String, hz: u64, argb: u32 },
    ClearSpots,
    /// Change the server address (reconnects).
    SetAddress(String),
    /// Receive I/Q from this receiver (TCI trx, 0 = RX1) on this channel (receive-only:
    /// sends `iq_start`, never changes the sample rate, which stays whatever ExpertSDR is
    /// set to). Another receiver's stream started earlier is stopped.
    IqStart(Sender<IqFrame>, u32),
    /// Stop receiving I/Q.
    IqStop,
    /// Receive this receiver's (TCI trx, 0 = RX1) demodulated audio on this channel
    /// (receive-only: sends `audio_start`, never changes the audio settings; the rate is
    /// ExpertSDR's). Another receiver's stream started earlier is stopped.
    AudioStart(Sender<AudioFrame>, u32),
    /// Stop receiving audio.
    AudioStop,
    /// Transmit this audio (mono, at `rate`) through TCI: keys the transmitter with the TCI
    /// audio source, answers the radio's TX_CHRONO requests with the samples, and returns
    /// to receive at the end. Progress and errors go to `progress`.
    TxAudio { samples: Arc<Vec<f32>>, rate: u32, progress: Arc<TxProgress> },
    /// Stop transmitting audio now (back to receive).
    TxAudioStop,
    Shutdown,
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// One block of I/Q samples from one receiver, centred on the panorama (DDS) frequency.
#[derive(Clone, Debug)]
pub struct IqFrame {
    pub rate: u32,
    /// We were transmitting when the frame arrived (see `RadioState::transmitting`).
    pub tx: bool,
    /// Interleaved I, Q.
    pub iq: Vec<f32>,
}

/// How a [`Command::TxAudio`] transmission is going.
#[derive(Debug, Default)]
pub struct TxProgress {
    /// Source samples sent so far.
    pub sent: std::sync::atomic::AtomicUsize,
    /// Finished (completed, stopped or failed); the transmitter has been told to go back to receive.
    pub done: std::sync::atomic::AtomicBool,
    pub error: Mutex<Option<String>>,
}

/// Audio being transmitted.
struct TxPlayer {
    src: Arc<Vec<f32>>,
    rate: u32,
    /// Position in `src`, samples.
    pos: f64,
    progress: Arc<TxProgress>,
    started: Instant,
    chrono: bool,
    /// Silent blocks sent after the end (so the radio plays out its buffer).
    tail: u32,
    /// We started the audio stream for this transmission (stop it afterwards).
    own_stream: bool,
}

impl TxPlayer {
    /// Answer a TX_CHRONO request (header `h`) with a TX_AUDIO_STREAM block: float32, the
    /// requested length and channels, at the requested rate.
    fn block(&mut self, rate: u32, length: usize, channels: usize) -> Vec<u8> {
        let ch = channels.max(1);
        let frames = length / ch;
        let mut b = Vec::with_capacity(64 + length * 4);
        for v in [0u32, rate, 3, 0, 0, (frames * ch) as u32, 2, ch as u32, 0, 0, 0, 0, 0, 0, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        let step = self.rate as f64 / rate.max(1) as f64;
        let n = self.src.len();
        for _ in 0..frames {
            let i = self.pos.floor() as usize;
            let f = (self.pos - i as f64) as f32;
            let s = if i + 1 < n { self.src[i] * (1.0 - f) + self.src[i + 1] * f } else if i < n { self.src[i] } else { 0.0 };
            for _ in 0..ch {
                b.extend(s.to_le_bytes());
            }
            self.pos += step;
        }
        self.progress.sent.store((self.pos as usize).min(n), std::sync::atomic::Ordering::Relaxed);
        if self.pos as usize >= n {
            self.tail += 1;
        }
        b
    }

    fn finished(&self) -> bool {
        self.tail > 3
    }
}

/// A TX_CHRONO request: (rate, length, channels).
fn parse_chrono(b: &[u8]) -> Option<(u32, usize, usize)> {
    if b.len() < 64 {
        return None;
    }
    let h = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
    (h(6) == 3).then(|| (h(1), h(5) as usize, h(7).max(1) as usize))
}

/// Longest wait for the radio's first TX_CHRONO before giving up the transmission.
const TX_CHRONO_WAIT: Duration = Duration::from_secs(3);

/// One block of one receiver's audio, mono (the first channel).
#[derive(Clone, Debug)]
pub struct AudioFrame {
    pub rate: u32,
    /// We were transmitting when the frame arrived.
    pub tx: bool,
    pub samples: Vec<f32>,
    /// Samples (per channel) of the frames right before this one that were dropped
    /// because the receiver fell behind: the audio has a gap of this length here.
    pub dropped: usize,
    /// When it arrived from the radio (for audio paced by the local clock).
    pub at: std::time::Instant,
}

fn samples(format: u32, p: &[u8]) -> Vec<f32> {
    match format {
        0 => p.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect(),
        1 => p.chunks_exact(3).map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8388608.0).collect(),
        2 => p.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2147483648.0).collect(),
        _ => p.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
    }
}

/// Decode a TCI binary stream message into an audio frame (stream type 1), keeping the
/// first channel, with the receiver it came from.
pub fn parse_audio(b: &[u8]) -> Option<(u32, AudioFrame)> {
    if b.len() < 64 {
        return None;
    }
    let h = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
    if h(6) != 1 {
        return None;
    }
    let ch = h(7).clamp(1, 8) as usize;
    let all = samples(h(2), &b[64..]);
    let n = (h(5) as usize).min(all.len());
    Some((h(0), AudioFrame { rate: h(1), tx: false, samples: all[..n].iter().step_by(ch).copied().collect(), dropped: 0, at: std::time::Instant::now() }))
}

/// Decode a TCI binary stream message into an I/Q frame, if it is one, with the receiver
/// it came from.
/// Header: 16 little-endian u32 (receiver, sample rate, format, codec, crc, length, type,
/// channels, reserved...); format 0..3 = int16, int24, int32, float32; type 0 = I/Q.
pub fn parse_iq(b: &[u8]) -> Option<(u32, IqFrame)> {
    if b.len() < 64 {
        return None;
    }
    let h = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
    if h(6) != 0 {
        return None;
    }
    let iq = samples(h(2), &b[64..]);
    Some((h(0), IqFrame { rate: h(1), tx: false, iq }))
}

pub struct TciClient {
    tx: Sender<Command>,
    pub state: Arc<Mutex<RadioState>>,
}

impl TciClient {
    /// Start the background connection to `address` (e.g. "127.0.0.1:40001").
    /// `notify` is called whenever state changes (used to repaint the UI).
    pub fn start(address: &str, notify: Notify) -> TciClient {
        let (tx, rx) = unbounded();
        let state = Arc::new(Mutex::new(RadioState { status: "Starting".into(), ..Default::default() }));
        let st = state.clone();
        let addr = address.to_string();
        thread::Builder::new()
            .name("tci".into())
            .spawn(move || run(addr, rx, st, notify))
            .expect("spawn tci thread");
        TciClient { tx, state }
    }

    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }

    pub fn snapshot(&self) -> RadioState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for TciClient {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
    }
}

fn set(state: &Arc<Mutex<RadioState>>, notify: &Notify, f: impl FnOnce(&mut RadioState)) {
    if let Ok(mut s) = state.lock() {
        f(&mut s);
    }
    notify();
}

fn run(mut addr: String, rx: Receiver<Command>, state: Arc<Mutex<RadioState>>, notify: Notify) {
    let mut backoff = Duration::from_millis(500);
    // The streams asked for: where to hand frames, and from which receiver.
    let mut iq: Option<(Sender<IqFrame>, u32)> = None;
    let mut audio: Option<(Sender<AudioFrame>, u32)> = None;
    let mut tx_play: Option<TxPlayer> = None;
    loop {
        set(&state, &notify, |s| {
            s.connected = false;
            if s.status.is_empty() || s.status == "Starting" {
                s.status = format!("Connecting to ExpertSDR at {addr}...");
            }
        });
        match connect(&addr) {
            Ok(ws) => {
                backoff = Duration::from_millis(500);
                set(&state, &notify, |s| {
                    s.status = format!("Connected to ExpertSDR at {addr}");
                });

                match session(ws, &rx, &state, &notify, &mut addr, &mut iq, &mut audio, &mut tx_play) {
                    Exit::Shutdown => return,
                    Exit::Reconnect(reason) => set(&state, &notify, |s| {
                        *s = RadioState { status: format!("Radio disconnected ({reason}); retrying..."), ..Default::default() };
                    }),
                }
            }
            Err(e) => set(&state, &notify, |s| {
                s.connected = false;
                s.status = format!("Waiting for ExpertSDR at {addr} ({e})");
            }),
        }
        // Wait before retrying, still handling address changes / shutdown.
        let until = Instant::now() + backoff;
        backoff = (backoff * 2).min(Duration::from_secs(5));
        while Instant::now() < until {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Command::Shutdown) => return,
                Ok(Command::SetAddress(a)) => {
                    addr = a;
                    break;
                }
                Ok(Command::IqStart(tx, n)) => iq = Some((tx, n)),
                Ok(Command::IqStop) => iq = None,
                Ok(Command::AudioStart(tx, n)) => audio = Some((tx, n)),
                Ok(Command::AudioStop) => audio = None,
                Ok(Command::TxAudio { progress, .. }) => tx_failed(&progress, "radio not connected"),
                _ => {}
            }
        }
    }
}

fn connect(addr: &str) -> Result<WebSocket<TcpStream>, String> {
    let sock = addr
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("bad address")?;
    let stream = TcpStream::connect_timeout(&sock, Duration::from_millis(800)).map_err(|e| short_err(&e))?;
    stream.set_nodelay(true).ok();
    let (ws, _) = client(format!("ws://{addr}/"), stream).map_err(|e| e.to_string())?;
    ws.get_ref().set_read_timeout(Some(Duration::from_millis(30))).ok();
    Ok(ws)
}

fn short_err(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::ConnectionRefused => "not running".into(),
        std::io::ErrorKind::TimedOut => "timed out".into(),
        _ => e.to_string(),
    }
}

enum Exit {
    Shutdown,
    Reconnect(String),
}

fn session(
    mut ws: WebSocket<TcpStream>,
    rx: &Receiver<Command>,
    state: &Arc<Mutex<RadioState>>,
    notify: &Notify,
    addr: &mut String,
    iq: &mut Option<(Sender<IqFrame>, u32)>,
    audio: &mut Option<(Sender<AudioFrame>, u32)>,
    tx_play: &mut Option<TxPlayer>,
) -> Exit {
    // A transmission never carries over a lost connection.
    if let Some(p) = tx_play.take() {
        tx_failed(&p.progress, "connection to the radio lost");
    }
    let mut ready = false;
    let mut last_rx = Instant::now();
    // Audio samples dropped since the last frame handed on.
    let mut dropped_audio = 0usize;
    let mut pinged = false;
    // CW speed: macro speed and keyer speed are kept equal. ExpertSDR3 drops a speed
    // change for 500 ms after the speed last changed (including on connect), so a wanted
    // speed is (re)sent until the radio reports it for both.
    let mut speed = SpeedSync::new();
    // CW text waiting for a speed change to take effect, oldest first. Dropped by a stop
    // and by a lost connection, so nothing is transmitted late.
    let mut held: Vec<String> = Vec::new();
    let mut held_since = Instant::now();
    loop {
        // Outgoing commands.
        while let Ok(cmd) = rx.try_recv() {
            let text = match cmd {
                Command::Shutdown => {
                    if let Some(p) = tx_play.take() {
                        let _ = ws.send(Message::text(end_tx(p, audio_rx(audio))));
                    }
                    let _ = ws.close(None);
                    return Exit::Shutdown;
                }
                Command::SetAddress(a) => {
                    *addr = a;
                    if let Some(p) = tx_play.take() {
                        let _ = ws.send(Message::text(end_tx(p, audio_rx(audio))));
                    }
                    let _ = ws.close(None);
                    return Exit::Reconnect("address changed".into());
                }
                Command::IqStart(tx, n) => {
                    let old = iq.replace((tx, n)).map(|o| o.1);
                    ready.then(|| switch("iq", old, n))
                }
                Command::IqStop => {
                    let was = iq.take().map(|o| o.1);
                    was.filter(|_| ready).map(|n| format!("iq_stop:{n};"))
                }
                Command::AudioStart(tx, n) => {
                    let old = audio.replace((tx, n)).map(|o| o.1);
                    // Receiver 0's stream also carries an audio transmission: keep it then.
                    let old = match (old, tx_play.as_mut()) {
                        (Some(0), Some(p)) => {
                            p.own_stream = n != 0; // stopped when the transmission ends
                            None
                        }
                        (o, _) => o,
                    };
                    ready.then(|| switch("audio", old, n))
                }
                Command::AudioStop => {
                    let was = audio.take().map(|o| o.1);
                    if let (Some(0), Some(p)) = (was, tx_play.as_mut()) {
                        p.own_stream = true; // stopped when the transmission ends
                    }
                    was.filter(|&n| ready && !(n == 0 && tx_play.is_some())).map(|n| format!("audio_stop:{n};"))
                }
                Command::TxAudio { samples, rate, progress } => {
                    if !ready {
                        tx_failed(&progress, "radio not ready");
                        None
                    } else if tx_play.is_some() {
                        tx_failed(&progress, "already transmitting");
                        None
                    } else {
                        // The transmission's audio goes with receiver 0's stream.
                        let own_stream = audio_rx(audio) != Some(0);
                        *tx_play = Some(TxPlayer { src: samples, rate, pos: 0.0, progress, started: Instant::now(), chrono: false, tail: 0, own_stream });
                        let start = if own_stream { "audio_start:0;" } else { "" };
                        Some(format!("{start}trx:0,true,tci;"))
                    }
                }
                Command::TxAudioStop => tx_play.take().map(|p| end_tx(p, audio_rx(audio))),
                Command::SetCwSpeed(w) => {
                    if let Ok(mut s) = state.lock() {
                        s.cw_speed_wpm = w;
                    }
                    speed.want(w);
                    notify();
                    None
                }
                // Text sent while a speed change is still on its way would go out at the old
                // speed: wait for the radio to confirm it.
                Command::SendCw(t) if !held.is_empty() || speed.macro_speed_pending() => {
                    if held.is_empty() {
                        held_since = Instant::now();
                    }
                    if let Ok(mut s) = state.lock() {
                        s.cw_sending = true;
                        s.cw_sent_at = Some(Instant::now());
                    }
                    held.push(t);
                    None
                }
                // Stop (Esc) also ends an audio transmission.
                Command::StopCw => {
                    held.clear();
                    let tx_end = tx_play.take().map(|p| end_tx(p, audio_rx(audio))).unwrap_or_default();
                    encode(&Command::StopCw, state).map(|t| tx_end + &t)
                }
                other => encode(&other, state),
            };
            if let Some(t) = text {
                log::debug!("TCI > {t}");
                if let Err(e) = ws.send(Message::text(t)) {
                    return Exit::Reconnect(e.to_string());
                }
            }
        }
        if let Some(t) = speed.due() {
            if let Err(e) = ws.send(Message::text(t)) {
                return Exit::Reconnect(e.to_string());
            }
        }
        if !held.is_empty() && (!speed.macro_speed_pending() || held_since.elapsed() > MAX_CW_HOLD) {
            for t in held.drain(..) {
                if let Some(t) = encode(&Command::SendCw(t), state) {
                    if let Err(e) = ws.send(Message::text(t)) {
                        return Exit::Reconnect(e.to_string());
                    }
                }
            }
        }
        // Incoming.
        match ws.read() {
            Ok(Message::Text(t)) => {
                last_rx = Instant::now();
                pinged = false;
                let mut changed = false;
                let mut now_ready = false;
                if let Ok(mut s) = state.lock() {
                    for cmd in t.as_str().split(';') {
                        let cmd = cmd.trim();
                        now_ready |= cmd == "ready";
                        speed.observe(cmd);
                        changed |= apply(&mut s, cmd);
                    }
                    // Keep showing the speed we're setting until the radio confirms it.
                    if let Some(w) = speed.wanted {
                        s.cw_speed_wpm = w;
                    }
                }
                if now_ready {
                    ready = true;
                    // Ask for S-meter / power / SWR reports twice a second (read-only).
                    let _ = ws.send(Message::text("rx_sensors_enable:true,500;tx_sensors_enable:true,500;"));
                    if let Some((_, n)) = iq {
                        let _ = ws.send(Message::text(format!("iq_start:{n};")));
                    }
                    if let Some((_, n)) = audio {
                        let _ = ws.send(Message::text(format!("audio_start:{n};")));
                    }
                }
                if changed {
                    notify();
                }
            }
            Ok(Message::Binary(b)) => {
                last_rx = Instant::now();
                if let (Some(p), Some((rate, len, ch))) = (tx_play.as_mut(), parse_chrono(&b)) {
                    p.chrono = true;
                    let block = p.block(rate, len, ch);
                    if let Err(e) = ws.send(Message::binary(block)) {
                        return Exit::Reconnect(e.to_string());
                    }
                    if p.finished() {
                        let t = end_tx(tx_play.take().unwrap(), audio_rx(audio));
                        if let Err(e) = ws.send(Message::text(t)) {
                            return Exit::Reconnect(e.to_string());
                        }
                    }
                }
                // Only the chosen receiver's frames (receiver 0's also come while we transmit).
                if let (Some((tx, _)), Some((_, mut f))) = (audio.as_ref(), parse_audio(&b).filter(|(n, _)| Some(*n) == audio_rx(audio))) {
                    f.tx = state.lock().is_ok_and(|s| s.transmitting());
                    f.dropped = dropped_audio;
                    match tx.try_send(f) {
                        Ok(()) => dropped_audio = 0,
                        // The receiver is behind: drop rather than block the radio link,
                        // and say how much went missing with the next frame.
                        Err(crossbeam_channel::TrySendError::Full(f)) => dropped_audio += f.samples.len(),
                        Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                            let n = audio.take().map(|o| o.1).unwrap_or(0);
                            if !(n == 0 && tx_play.is_some()) {
                                let _ = ws.send(Message::text(format!("audio_stop:{n};")));
                            }
                        }
                    }
                }
                let iq_rx = iq.as_ref().map(|o| o.1);
                if let (Some((tx, _)), Some((_, mut f))) = (iq.as_ref(), parse_iq(&b).filter(|(n, _)| Some(*n) == iq_rx)) {
                    f.tx = state.lock().is_ok_and(|s| s.transmitting());
                    // Drop frames rather than block the radio link if the decoder falls behind.
                    if let Err(crossbeam_channel::TrySendError::Disconnected(_)) = tx.try_send(f) {
                        let n = iq.take().map(|o| o.1).unwrap_or(0);
                        let _ = ws.send(Message::text(format!("iq_stop:{n};")));
                    }
                }
            }
            Ok(Message::Close(_)) => return Exit::Reconnect("closed by radio".into()),
            Ok(_) => last_rx = Instant::now(),
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
            {
                // The radio never asked for TX audio: give up rather than sit in transmit.
                if tx_play.as_ref().is_some_and(|p| !p.chrono && p.started.elapsed() > TX_CHRONO_WAIT) {
                    let p = tx_play.take().unwrap();
                    *p.progress.error.lock().unwrap() = Some("the radio didn't ask for TCI audio (is ExpertSDR's TCI audio enabled?)".into());
                    let _ = ws.send(Message::text(end_tx(p, audio_rx(audio))));
                }
                // Idle: ask for the frequency now and then so a dead link is noticed.
                if last_rx.elapsed() > Duration::from_secs(5) && !pinged {
                    pinged = ws.send(Message::text("vfo:0,0;")).is_ok();
                }
                if last_rx.elapsed() > Duration::from_secs(12) {
                    return Exit::Reconnect("no data from radio".into());
                }
            }
            Err(e) => return Exit::Reconnect(e.to_string()),
        }
    }
}

/// Back to receive after a TCI audio transmission. `rx_audio`: the receiver whose audio
/// we are receiving, if any (its stream is kept, and asked for again in case stopping
/// receiver 0's stream stopped it too).
fn end_tx(p: TxPlayer, rx_audio: Option<u32>) -> String {
    p.progress.done.store(true, std::sync::atomic::Ordering::Relaxed);
    let stop = match rx_audio {
        _ if !p.own_stream => String::new(),
        None => "audio_stop:0;".into(),
        Some(0) => String::new(),
        Some(n) => format!("audio_stop:0;audio_start:{n};"),
    };
    format!("trx:0,false;{stop}")
}

/// The receiver whose audio is being received, if any.
fn audio_rx(audio: &Option<(Sender<AudioFrame>, u32)>) -> Option<u32> {
    audio.as_ref().map(|o| o.1)
}

/// Commands to move a stream (`iq` or `audio`) from receiver `old` (if any) to `new`.
fn switch(kind: &str, old: Option<u32>, new: u32) -> String {
    match old {
        Some(o) if o != new => format!("{kind}_stop:{o};{kind}_start:{new};"),
        _ => format!("{kind}_start:{new};"),
    }
}

fn tx_failed(p: &TxProgress, why: &str) {
    *p.error.lock().unwrap() = Some(why.into());
    p.done.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Longest wait for a speed change before CW text is sent anyway.
const MAX_CW_HOLD: Duration = Duration::from_millis(2000);

/// Keeps the radio's macro speed and keyer speed equal to the wanted value.
struct SpeedSync {
    macros: Option<u32>,
    keyer: Option<u32>,
    wanted: Option<u32>,
    last_change: Instant,
    last_send: Option<Instant>,
    tries: u32,
}

impl SpeedSync {
    fn new() -> Self {
        SpeedSync { macros: None, keyer: None, wanted: None, last_change: Instant::now(), last_send: None, tries: 0 }
    }

    fn want(&mut self, w: u32) {
        self.wanted = Some(w.clamp(1, 60));
        self.tries = 0;
        self.last_send = None;
    }

    /// A new speed is wanted but the radio hasn't confirmed it for CW text yet.
    fn macro_speed_pending(&self) -> bool {
        matches!((self.wanted, self.macros), (Some(w), Some(m)) if w != m)
    }

    /// Track speed reports; if only one of the two speeds changes on the radio
    /// (e.g. the keyer knob), bring the other one along.
    fn observe(&mut self, msg: &str) {
        let (name, arg) = msg.split_once(':').unwrap_or((msg, ""));
        let Ok(v) = arg.trim().parse::<u32>() else { return };
        let name = name.to_ascii_lowercase();
        let prev = match name.as_str() {
            "cw_macros_speed" => self.macros.replace(v),
            "cw_keyer_speed" => self.keyer.replace(v),
            _ => return,
        };
        if prev.is_some() && prev != Some(v) {
            self.last_change = Instant::now();
            if self.wanted.is_none() || self.wanted == prev {
                // Changed on the radio: adopt it for both.
                self.want(v);
            }
        }
        if let Some(w) = self.wanted {
            if self.macros == Some(w) && self.keyer == Some(w) {
                self.wanted = None;
            }
        }
    }

    /// The command to send now, if any.
    fn due(&mut self) -> Option<String> {
        let w = self.wanted?;
        if self.macros.is_none() || self.keyer.is_none() {
            return None; // wait for the radio's initial state
        }
        if self.macros == Some(w) && self.keyer == Some(w) {
            self.wanted = None;
            return None;
        }
        let quiet = self.last_change.elapsed() > Duration::from_millis(600);
        let spaced = self.last_send.map(|t| t.elapsed() > Duration::from_millis(700)).unwrap_or(true);
        if quiet && spaced && self.tries < 6 {
            self.tries += 1;
            self.last_send = Some(Instant::now());
            return Some(format!("cw_macros_speed:{w};cw_keyer_speed:{w};"));
        }
        if self.tries >= 6 {
            self.wanted = None;
        }
        None
    }
}

/// About how long `text` takes to send at `wpm`, with a second to spare: dit = 1.2/wpm s,
/// letters with their gap about 12 dits on average, figures 20, a space 4 more.
fn cw_duration(text: &str, wpm: u32) -> Duration {
    let dits: u32 = text
        .chars()
        .map(|c| match c {
            ' ' => 4,
            c if c.is_ascii_digit() => 20,
            c if c.is_ascii_alphabetic() => 12,
            _ => 20,
        })
        .sum();
    Duration::from_secs_f32(dits as f32 * 1.2 / wpm.clamp(5, 60) as f32 + 1.0)
}

/// TCI text arguments can't contain the protocol's separators.
fn clean_cw(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            ':' | ',' | ';' => ' ',
            c => c.to_ascii_uppercase(),
        })
        .collect()
}

fn encode(cmd: &Command, state: &Arc<Mutex<RadioState>>) -> Option<String> {
    Some(match cmd {
        Command::SetFreq(hz) => format!("vfo:0,0,{hz};"),
        Command::SetDds(hz) => format!("dds:0,{hz};"),
        Command::SetMode(m) => format!("modulation:0,{};", m.to_ascii_lowercase()),
        Command::Ptt(on) => format!("trx:0,{on};"),
        Command::Tune(on) => format!("tune:0,{on};"),
        Command::SendCw(t) => {
            if let Ok(mut s) = state.lock() {
                s.cw_sending = true;
                s.cw_sent_at = Some(Instant::now());
                s.cw_until = Some(Instant::now() + cw_duration(t, s.cw_speed_wpm));
            }
            format!("cw_macros:0,{};", clean_cw(t))
        }
        Command::StopCw => {
            if let Ok(mut s) = state.lock() {
                s.cw_sending = false;
            }
            "cw_macros_stop;".into()
        }
        Command::SetCwSpeed(_) => return None, // handled by SpeedSync
        Command::Spot { call, mode, hz, argb } => format!("spot:{},{},{hz},{argb},{};", clean_cw(call), mode.to_ascii_lowercase(), clean_cw(call)),
        Command::ClearSpots => "spot_clear;".into(),
        Command::Shutdown
        | Command::SetAddress(_)
        | Command::IqStart(..)
        | Command::IqStop
        | Command::AudioStart(..)
        | Command::AudioStop
        | Command::TxAudio { .. }
        | Command::TxAudioStop => return None,
    })
}

/// Apply one "name:args" message to the state. Returns true if something changed.
pub fn apply(s: &mut RadioState, msg: &str) -> bool {
    if msg.is_empty() {
        return false;
    }
    let (name, args) = msg.split_once(':').unwrap_or((msg, ""));
    let a: Vec<&str> = args.split(',').map(str::trim).collect();
    let b = |i: usize| a.get(i).map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false);
    let rx0 = a.first().map(|v| *v == "0").unwrap_or(false);
    let trx: Option<u32> = a.first().and_then(|v| v.parse().ok());
    // Every receiver's VFO A, panorama, mode and on/off (read-only), beside receiver 0's
    // own fields below.
    let per_rx = matches!(name.to_ascii_lowercase().as_str(), "vfo" | "dds" | "modulation" | "rx_enable");
    if let Some(r) = trx.filter(|_| per_rx).and_then(|n| s.rx_mut(n)) {
        match name.to_ascii_lowercase().as_str() {
            "vfo" if a.len() >= 3 && a[1] == "0" => r.vfo_a_hz = a[2].parse().unwrap_or(0),
            "dds" if a.len() >= 2 => r.dds_hz = a[1].parse().unwrap_or(0),
            "modulation" if a.len() >= 2 => r.mode = a[1].to_ascii_uppercase(),
            "rx_enable" if a.len() >= 2 => {
                r.enabled = Some(b(1));
                return true;
            }
            _ => {}
        }
    }
    match name.to_ascii_lowercase().as_str() {
        "trx_count" => s.trx_count = a[0].parse().unwrap_or(0),
        "device" => s.device = args.to_string(),
        "ready" => {
            s.connected = true;
            s.status = if s.device.is_empty() { "Radio connected".into() } else { format!("Connected to {}", s.device) };
        }
        "vfo" if rx0 && a.len() >= 3 => {
            let hz = a[2].parse().unwrap_or(0);
            if a[1] == "0" {
                s.vfo_a_hz = hz
            } else {
                s.vfo_b_hz = hz
            }
            s.connected = true;
        }
        "modulation" if rx0 && a.len() >= 2 => s.mode = a[1].to_ascii_uppercase(),
        "dds" if rx0 && a.len() >= 2 => s.dds_hz = a[1].parse().unwrap_or(0),
        "trx" if rx0 => {
            let was = s.ptt;
            s.ptt = b(1);
            // Macro finished (radio back to receive) -> no longer sending.
            if was && !s.ptt {
                s.cw_sending = false;
            }
        }
        "tune" if rx0 => s.tune = b(1),
        "split_enable" if rx0 => s.split = b(1),
        "tx_frequency" => s.tx_hz = a[0].parse().unwrap_or(0),
        "cw_macros_speed" | "cw_keyer_speed" => s.cw_speed_wpm = a[0].parse().unwrap_or(s.cw_speed_wpm),
        "cw_macros_empty" | "cw_macros_stop" => s.cw_sending = false,
        "rx_smeter" if rx0 && a.len() >= 3 => s.smeter_dbm = a[2].parse().ok(),
        "rx_channel_sensors" if rx0 && a.len() >= 3 => s.smeter_dbm = a[2].parse().ok(),
        "rx_sensors" if rx0 && a.len() >= 2 => s.smeter_dbm = a[1].parse().ok(),
        // tx_sensors:rx,mic_dB,power_W,peak_W,swr
        "tx_sensors" if rx0 && a.len() >= 5 => {
            s.tx_power_w = a[2].parse().ok();
            s.swr = a[4].parse().ok();
        }
        // Spot clicked on the panorama (TCI 2.x, plus the legacy form for channel A).
        "rx_clicked_on_spot" if rx0 && a.len() >= 4 => {
            s.spot_click = Some((a[2].to_ascii_uppercase(), a[3].parse().unwrap_or(0)));
            s.spot_click_seq += 1;
        }
        "clicked_on_spot" if a.len() >= 2 => {
            s.spot_click = Some((a[0].to_ascii_uppercase(), a[1].parse().unwrap_or(0)));
            s.spot_click_seq += 1;
        }
        "tx_power" => s.tx_power_w = a[0].parse().ok(),
        "tx_swr" => s.swr = a[0].parse().ok(),
        "vfo" | "dds" | "modulation" => {} // another receiver's (kept above)
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_state() {
        let mut s = RadioState::default();
        for m in "device:SunSDR2DX;vfo:0,0,14074000;vfo:0,1,14076000;modulation:0,cw;trx:0,true;cw_macros_speed:26;rx_smeter:0,0,-87.5;ready;".split(';') {
            apply(&mut s, m);
        }
        assert!(s.connected);
        assert_eq!(s.status, "Connected to SunSDR2DX");
        assert_eq!(s.vfo_a_hz, 14_074_000);
        assert_eq!(s.vfo_b_hz, 14_076_000);
        assert_eq!(s.log_mode(), "CW");
        assert!(s.ptt);
        assert_eq!(s.cw_speed_wpm, 26);
        assert_eq!(s.smeter_dbm, Some(-87.5));
        assert_eq!(s.freq_khz(), Some(14074.0));
        assert!(!s.is_split());
        apply(&mut s, "split_enable:0,true");
        apply(&mut s, "tx_frequency:14076000");
        assert!(s.is_split());
        assert_eq!(s.tx_khz(), Some(14076.0)); // VFO B
        apply(&mut s, "rx_clicked_on_spot:0,0,rn6lhf,7147500");
        assert_eq!(s.spot_click, Some(("RN6LHF".into(), 7_147_500)));
        assert_eq!(s.spot_click_seq, 1);
        apply(&mut s, "clicked_on_spot:VK9XY,14027000");
        assert_eq!(s.spot_click.as_ref().unwrap().0, "VK9XY");
        assert_eq!(s.spot_click_seq, 2);
    }

    #[test]
    fn encodes() {
        let st = Arc::new(Mutex::new(RadioState::default()));
        assert_eq!(encode(&Command::SendCw("cq de 9v1zv, k".into()), &st).unwrap(), "cw_macros:0,CQ DE 9V1ZV  K;");
        assert!(st.lock().unwrap().cw_sending);
        {
            let mut s = st.lock().unwrap();
            assert!(s.cw_busy());
            apply(&mut s, "trx:0,true");
            apply(&mut s, "trx:0,false");
            assert!(!s.cw_sending, "macro done when radio returns to RX");
            s.cw_sending = true;
        }
        assert_eq!(encode(&Command::StopCw, &st).unwrap(), "cw_macros_stop;");
        assert!(!st.lock().unwrap().cw_sending);
        assert_eq!(encode(&Command::SetFreq(7_010_000), &st).unwrap(), "vfo:0,0,7010000;");
        assert_eq!(encode(&Command::SetMode("USB".into()), &st).unwrap(), "modulation:0,usb;");
        // speed sync: waits for initial state and the 600 ms quiet time, then sets both
        let mut sp = SpeedSync::new();
        sp.want(28);
        assert_eq!(sp.due(), None);
        sp.observe("cw_macros_speed:30");
        sp.observe("cw_keyer_speed:30");
        sp.last_change = Instant::now() - Duration::from_secs(1);
        assert_eq!(sp.due().as_deref(), Some("cw_macros_speed:28;cw_keyer_speed:28;"));
        sp.observe("cw_macros_speed:28");
        sp.observe("cw_keyer_speed:28");
        assert_eq!(sp.wanted, None);
        // keyer knob turned on the radio: macros follow
        sp.observe("cw_keyer_speed:33");
        assert_eq!(sp.wanted, Some(33));
        sp.last_change = Instant::now() - Duration::from_secs(1);
        assert_eq!(sp.due().as_deref(), Some("cw_macros_speed:33;cw_keyer_speed:33;"));
    }

    /// A fake TCI server: the client connects by itself and receives state.
    #[test]
    fn autoconnects_to_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(s).unwrap();
            ws.send(Message::text("device:TestSDR;vfo:0,0,7010000;modulation:0,cw;ready;")).unwrap();
            // Expect a CW macro from the client.
            loop {
                if let Ok(Message::Text(t)) = ws.read() {
                    if t.starts_with("cw_macros:") {
                        return t.to_string();
                    }
                }
            }
        });
        let c = TciClient::start(&addr, Arc::new(|| {}));
        let t0 = Instant::now();
        while !c.snapshot().connected && t0.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(20));
        }
        let s = c.snapshot();
        assert!(s.connected, "{}", s.status);
        assert_eq!(s.vfo_a_hz, 7_010_000);
        c.send(Command::SendCw("TEST".into()));
        assert_eq!(server.join().unwrap(), "cw_macros:0,TEST;");
    }

    /// Text sent right after a speed change waits for the radio to confirm the speed, and a
    /// stop drops text that is still waiting.
    #[test]
    fn cw_text_waits_for_speed_change() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(s).unwrap();
            ws.send(Message::text("device:TestSDR;cw_macros_speed:25;cw_keyer_speed:25;ready;")).unwrap();
            let mut log = Vec::new();
            loop {
                let Ok(Message::Text(t)) = ws.read() else { continue };
                for m in t.as_str().split(';').filter(|m| m.starts_with("cw_")) {
                    log.push(m.to_string());
                    if m.starts_with("cw_macros_speed:") || m.starts_with("cw_keyer_speed:") {
                        ws.send(Message::text(format!("{m};"))).unwrap();
                    }
                    if m == "cw_macros:0,END" {
                        return log;
                    }
                }
            }
        });
        let c = TciClient::start(&addr, Arc::new(|| {}));
        let t0 = Instant::now();
        while !c.snapshot().connected && t0.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(20));
        }
        c.send(Command::SetCwSpeed(15));
        c.send(Command::SendCw("SLOW".into()));
        c.send(Command::SendCw("SECOND".into()));
        thread::sleep(Duration::from_millis(1500));
        c.send(Command::SetCwSpeed(30));
        c.send(Command::SendCw("DROPPED".into()));
        c.send(Command::StopCw);
        thread::sleep(Duration::from_millis(1500));
        c.send(Command::SendCw("END".into()));
        let expect = [
            "cw_macros_speed:15", "cw_keyer_speed:15", "cw_macros:0,SLOW", "cw_macros:0,SECOND",
            "cw_macros_stop", "cw_macros_speed:30", "cw_keyer_speed:30", "cw_macros:0,END",
        ];
        assert_eq!(server.join().unwrap(), expect);
    }

    #[test]
    fn tracks_every_receiver() {
        let mut s = RadioState::default();
        for m in "trx_count:3;dds:0,7021660;dds:1,7793100;vfo:0,0,7020800;vfo:1,0,7793100;vfo:1,1,14175000;vfo:2,0,3520000;modulation:1,usb;rx_enable:1,false;rx_enable:2,true;cw_macros_speed:5".split(';') {
            apply(&mut s, m);
        }
        assert_eq!(s.receivers(), 3);
        assert_eq!(s.vfo_a_hz, 7_020_800, "RX1's own fields stay");
        assert_eq!(s.mode, "");
        let r1 = s.receiver(1).unwrap();
        assert_eq!((r1.vfo_a_hz, r1.dds_hz, r1.mode.as_str()), (7_793_100, 7_793_100, "USB"));
        assert_eq!(s.receiver(0).unwrap().dds_hz, 7_021_660);
        assert!(s.rx_off(1) && !s.rx_off(2) && !s.rx_off(0));
        assert_eq!(s.receiver(2).unwrap().vfo_a_hz, 3_520_000);
        assert_eq!(s.rx.len(), 3, "a speed is not a receiver");
        assert_eq!(RadioState::default().receivers(), 1);
    }

    /// Streams follow the receiver asked for: the old one is stopped, frames from other
    /// receivers are dropped, and nothing but stream commands is sent.
    #[test]
    fn streams_follow_the_chosen_receiver() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(s).unwrap();
            ws.get_ref().set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            ws.send(Message::text("device:TestSDR;trx_count:3;ready;")).unwrap();
            let frame = |rx: u32, v: f32| {
                let mut b = Vec::new();
                for h in [rx, 12000, 3, 0, 0, 2, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
                    b.extend(h.to_le_bytes());
                }
                for x in [v, v] {
                    b.extend(x.to_le_bytes());
                }
                Message::binary(b)
            };
            let mut seen = String::new();
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(5) {
                if let Ok(Message::Text(t)) = ws.read() {
                    seen.push_str(&t);
                }
                // Every receiver streams; the client must keep only its own.
                for rx in 0..3 {
                    let _ = ws.send(frame(rx, rx as f32));
                }
                if seen.contains("audio_stop:2;") {
                    break;
                }
            }
            seen
        });
        let c = TciClient::start(&addr, Arc::new(|| {}));
        let (tx, rx) = crossbeam_channel::bounded(10000);
        c.send(Command::AudioStart(tx.clone(), 1));
        let f = rx.recv_timeout(Duration::from_secs(5)).expect("RX2 audio");
        assert_eq!(f.samples, vec![1.0]);
        for _ in 0..20 {
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().samples, vec![1.0], "only RX2");
        }
        c.send(Command::AudioStart(tx, 2));
        let t0 = Instant::now();
        while rx.recv_timeout(Duration::from_secs(2)).unwrap().samples != vec![2.0] {
            assert!(t0.elapsed() < Duration::from_secs(3));
        }
        // After the switch, RX3 only.
        thread::sleep(Duration::from_millis(100));
        while rx.try_recv().is_ok() {}
        for _ in 0..20 {
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().samples, vec![2.0], "only RX3");
        }
        c.send(Command::AudioStop);
        let seen = server.join().unwrap();
        assert!(seen.contains("audio_start:1;"), "{seen}");
        assert!(seen.contains("audio_stop:1;audio_start:2;"), "{seen}");
        assert!(seen.contains("audio_stop:2;"), "{seen}");
        for bad in ["trx:", "tune", "cw_macros", "vfo:", "modulation:", "dds:", "rx_enable", "samplerate"] {
            assert!(!seen.contains(bad), "sent {bad}: {seen}");
        }
    }

    #[test]
    fn audio_frames_keep_the_first_channel() {
        let mut b = Vec::new();
        for v in [0u32, 12000, 3, 0, 0, 6, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        for v in [0.5f32, 0.4, -0.25, -0.2, 1.0, 0.9] {
            b.extend(v.to_le_bytes());
        }
        let (n, f) = parse_audio(&b).unwrap();
        assert_eq!(n, 0);
        assert_eq!(f.rate, 12000);
        assert_eq!(f.samples, vec![0.5, -0.25, 1.0]);
        assert!(parse_iq(&b).is_none(), "audio is not I/Q");
        b[0] = 2; // receiver 2 (RX3)
        assert_eq!(parse_audio(&b).unwrap().0, 2);
        b[24] = 0; // type 0 = I/Q
        assert!(parse_audio(&b).is_none());
    }

    /// TCI audio transmission against a fake radio: keys with the TCI source, answers each
    /// TX_CHRONO with the audio (resampled to the radio's rate, both channels), and goes
    /// back to receive at the end.
    #[test]
    fn tx_audio_answers_chrono() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(s).unwrap();
            ws.get_ref().set_read_timeout(Some(Duration::from_millis(50))).unwrap();
            ws.send(Message::text("device:TestSDR;ready;")).unwrap();
            let mut text = String::new();
            let mut got: Vec<f32> = Vec::new();
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(5) {
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        text.push_str(&t);
                        if text.contains("trx:0,false") {
                            return (text, got);
                        }
                    }
                    Ok(Message::Binary(b)) => {
                        let h = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
                        assert_eq!((h(1), h(2), h(6), h(7)), (24000, 3, 2, 2), "rate, float32, TX audio, stereo");
                        let v: Vec<f32> = b[64..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
                        assert_eq!(v.len(), h(5) as usize);
                        got.extend(v.chunks_exact(2).map(|c| c[0]));
                    }
                    _ => {}
                }
                if text.contains("trx:0,true,tci") {
                    // TX_CHRONO: 24 kHz, 512 real samples, 2 channels.
                    let mut c = Vec::new();
                    for v in [0u32, 24000, 3, 0, 0, 512, 3, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
                        c.extend(v.to_le_bytes());
                    }
                    c.extend(vec![0u8; 512 * 4]);
                    ws.send(Message::binary(c)).unwrap();
                }
            }
            (text, got)
        });
        let c = TciClient::start(&addr, Arc::new(|| {}));
        let t0 = Instant::now();
        while !c.snapshot().connected && t0.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(20));
        }
        // 0.1 s ramp at 12 kHz: 1200 samples, played at 24 kHz as 2400.
        let src: Vec<f32> = (0..1200).map(|i| i as f32 / 1200.0).collect();
        let progress = Arc::new(TxProgress::default());
        c.send(Command::TxAudio { samples: Arc::new(src), rate: 12000, progress: progress.clone() });
        let (text, got) = server.join().unwrap();
        assert!(text.contains("audio_start:0;trx:0,true,tci;"), "{text}");
        assert!(text.contains("trx:0,false;audio_stop:0;"), "{text}");
        assert!(progress.done.load(std::sync::atomic::Ordering::Relaxed));
        assert!(progress.error.lock().unwrap().is_none());
        assert!(got.len() >= 2400);
        assert!((got[1000] - 500.0 / 1200.0).abs() < 1e-3, "{}", got[1000]);
        assert!(got[2400..].iter().all(|&s| s == 0.0), "silence after the end");
    }

    #[test]
    fn iq_stream_is_receive_only() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(s).unwrap();
            ws.send(Message::text("device:TestSDR;dds:0,14035000;vfo:0,0,14022000;ready;")).unwrap();
            let mut seen = Vec::new();
            loop {
                if let Ok(Message::Text(t)) = ws.read() {
                    seen.push(t.to_string());
                    if t.contains("iq_start") {
                        break;
                    }
                }
            }
            // One float32 frame: header + 2 complex samples.
            let mut b = Vec::new();
            for v in [0u32, 96000, 3, 0, 0, 4, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            for v in [0.5f32, -0.25, 1.0, 0.0] {
                b.extend(v.to_le_bytes());
            }
            ws.send(Message::binary(b)).unwrap();
            loop {
                if let Ok(Message::Text(t)) = ws.read() {
                    seen.push(t.to_string());
                    if t.contains("iq_stop") {
                        return seen.join("");
                    }
                }
            }
        });
        let c = TciClient::start(&addr, Arc::new(|| {}));
        let (tx, rx) = crossbeam_channel::bounded(4);
        c.send(Command::IqStart(tx, 0));
        let f = rx.recv_timeout(Duration::from_secs(5)).expect("an I/Q frame");
        assert_eq!(f.rate, 96000);
        assert_eq!(f.iq, vec![0.5, -0.25, 1.0, 0.0]);
        assert_eq!(c.snapshot().dds_hz, 14_035_000);
        c.send(Command::IqStop);
        let seen = server.join().unwrap();
        assert!(seen.contains("iq_start:0;"), "{seen}");
        assert!(!seen.contains("iq_samplerate"), "the rate is ExpertSDR's to set: {seen}");
        for bad in ["trx", "tune", "cw_macros", "vfo:", "modulation:"] {
            assert!(!seen.contains(bad), "sent {bad}: {seen}");
        }
    }
}

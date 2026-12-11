//! Receive-only I/Q capture from ExpertSDR over TCI, for testing the CW decoder.
//!
//! cargo run --release -p radio --example tci_iq_capture -- [seconds] [address]
//!
//! It sends only `iq_start` and `iq_stop`: it never keys the radio or changes its settings.
//! The sample rate is whatever ExpertSDR is set to, read from the frame headers; recording
//! stops if it changes. Writes captures/iq_<dds Hz>_<rate>.iq as float32 I/Q pairs,
//! little-endian, no header, and a .txt with the radio state seen.
use std::io::Write;
use std::time::{Duration, Instant};
use tungstenite::Message;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let secs: u64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(120);
    let addr = a.get(2).cloned().unwrap_or("127.0.0.1:40001".into());
    let s = std::net::TcpStream::connect(&addr).expect("connect to ExpertSDR TCI");
    s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let (mut ws, _) = tungstenite::client(format!("ws://{addr}/"), s).expect("websocket");
    let mut log = String::new();
    let mut dds = String::new();
    let mut started: Option<Instant> = None;
    let t0 = Instant::now();
    let mut data: Vec<f32> = Vec::new();
    let mut frames = 0u64;
    let mut rate: Option<u32> = None;
    loop {
        if started.is_none() && t0.elapsed() > Duration::from_secs(10) {
            eprintln!("no 'ready' from the radio within 10 s");
            break;
        }
        if let Some(st) = started {
            if st.elapsed() > Duration::from_secs(secs) {
                break;
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                for m in t.as_str().split(';').map(str::trim).filter(|m| !m.is_empty()) {
                    if m.starts_with("dds:0") || m.starts_with("vfo:0") || m.starts_with("modulation:0")
                        || m.starts_with("iq_") || m.starts_with("protocol") || m.starts_with("device") || m == "ready"
                    {
                        log.push_str(&format!("{:>7.2}s {m}\n", t0.elapsed().as_secs_f32()));
                    }
                    if let Some(v) = m.strip_prefix("dds:0,") {
                        dds = v.to_string();
                    }
                    if m == "ready" && started.is_none() {
                        // Receive-only: ask for the I/Q stream of receiver 0.
                        let c = "iq_start:0;";
                        ws.send(Message::text(c)).unwrap();
                        log.push_str(&format!("{:>7.2}s > {c}\n", t0.elapsed().as_secs_f32()));
                        started = Some(Instant::now());
                        eprintln!("recording {secs} s...");
                    }
                }
            }
            Ok(Message::Binary(b)) => {
                if b.len() < 64 {
                    continue;
                }
                let h: Vec<u32> = b[..64].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
                // h: receiver, sample_rate, format, codec, crc, length, type, channels, ...
                if h[6] != 0 || h[0] != 0 {
                    continue; // not receiver 0 I/Q
                }
                if let Some(r) = rate.filter(|r| *r != h[1]) {
                    eprintln!("sample rate changed from {r} to {}; stopping", h[1]);
                    break;
                }
                if rate.is_none() {
                    rate = Some(h[1]);
                    log.push_str(&format!("first I/Q frame header: {:?} ({} payload bytes)\n", &h[..8], b.len() - 64));
                }
                let p = &b[64..];
                match h[2] {
                    0 => data.extend(p.chunks_exact(2).map(|c| i16::from_le_bytes(c.try_into().unwrap()) as f32 / 32768.0)),
                    1 => data.extend(p.chunks_exact(3).map(|c| ((i32::from_le_bytes([0, c[0], c[1], c[2]])) >> 8) as f32 / 8388608.0)),
                    2 => data.extend(p.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap()) as f32 / 2147483648.0)),
                    _ => data.extend(p.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()))),
                }
                frames += 1;
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => {
                eprintln!("TCI error: {e}");
                break;
            }
        }
    }
    // KEEP_IQ: another program (QuickLog's decoder) is using the stream, leave it running.
    if std::env::var("KEEP_IQ").is_err() {
        let _ = ws.send(Message::text("iq_stop:0;"));
    }
    let _ = ws.close(None);
    let Some(rate) = rate else {
        eprintln!("{log}no I/Q frames received, nothing written");
        std::process::exit(1);
    };
    std::fs::create_dir_all("captures").unwrap();
    let base = format!("captures/iq_{}_{}", if dds.is_empty() { "unknown".into() } else { dds.clone() }, rate);
    let mut f = std::fs::File::create(format!("{base}.iq")).unwrap();
    for v in &data {
        f.write_all(&v.to_le_bytes()).unwrap();
    }
    log.push_str(&format!("frames {frames}, samples {} ({:.1} s at {rate})\n", data.len() / 2, data.len() as f32 / 2.0 / rate as f32));
    std::fs::write(format!("{base}.txt"), &log).unwrap();
    println!("{log}wrote {base}.iq");
}

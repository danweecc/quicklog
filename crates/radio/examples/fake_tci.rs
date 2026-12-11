//! A stand-in TCI server for testing: plays a recorded I/Q file in real time.
//! cargo run -p radio --example fake_tci -- <file.iq> <rate> <dds Hz> <vfo Hz> [port]
use std::time::{Duration, Instant};
use tungstenite::Message;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).unwrap();
    let rate: u32 = a[2].parse().unwrap();
    let dds = &a[3];
    let vfo = &a[4];
    let port = a.get(5).cloned().unwrap_or("40001".into());
    let l = std::net::TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    for s in l.incoming() {
        let s = s.unwrap();
        let mut ws = tungstenite::accept(s).unwrap();
        ws.get_ref().set_read_timeout(Some(Duration::from_millis(5))).ok();
        ws.send(Message::text(format!("protocol:ExpertSDR3,2.1;device:SunSDR2DX;dds:0,{dds};vfo:0,0,{vfo};modulation:0,CW;ready;"))).unwrap();
        let mut on = false;
        let mut pos = 0usize;
        let t0 = Instant::now();
        let mut sent = 0u64;
        let mut ping = Instant::now();
        loop {
            match ws.read() {
                Ok(Message::Text(t)) => {
                    eprintln!("< {t}");
                    if t.contains("iq_start") {
                        on = true;
                    }
                    if t.contains("iq_stop") {
                        on = false;
                    }
                }
                Ok(Message::Close(_)) => break,
                Err(tungstenite::Error::Io(_)) => {}
                Err(_) => break,
                _ => {}
            }
            let due = (t0.elapsed().as_secs_f64() * rate as f64 / 2048.0) as u64;
            while on && sent < due {
                let mut b = Vec::with_capacity(64 + 16384);
                for v in [0u32, rate, 3, 0, 0, 4096, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
                    b.extend(v.to_le_bytes());
                }
                if pos + 16384 > data.len() {
                    pos = 0;
                }
                b.extend_from_slice(&data[pos..pos + 16384]);
                pos += 16384;
                sent += 1;
                if ws.send(Message::binary(b)).is_err() {
                    break;
                }
            }
            if !on {
                sent = (t0.elapsed().as_secs_f64() * rate as f64 / 2048.0) as u64;
            }
            // Keep the link alive like the radio does.
            if ping.elapsed() > Duration::from_secs(2) {
                ping = Instant::now();
                let _ = ws.send(Message::text(format!("vfo:0,0,{vfo};")));
            }
        }
    }
}

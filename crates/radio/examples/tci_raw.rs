//! Read-only: dump raw TCI text for a few seconds (enables sensor reports only).
use std::time::{Duration, Instant};
use tungstenite::Message;
fn main() {
    let addr = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:40001".into());
    let s = std::net::TcpStream::connect(&addr).unwrap();
    s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let (mut ws, _) = tungstenite::client(format!("ws://{addr}/"), s).unwrap();
    let t = Instant::now();
    let mut sent = false;
    let mut seen = std::collections::BTreeMap::<String, String>::new();
    while t.elapsed() < Duration::from_secs(5) {
        if let Ok(Message::Text(txt)) = ws.read() {
            for m in txt.as_str().split(';').filter(|m| !m.is_empty()) {
                let k = m.split(':').next().unwrap().to_string();
                seen.entry(k).or_insert_with(|| m.to_string());
                if m == "ready" && !sent {
                    ws.send(Message::text("rx_sensors_enable:true,500;tx_sensors_enable:true,500;")).unwrap();
                    sent = true;
                }
            }
        }
    }
    for v in seen.values() { println!("{}", &v[..v.len().min(120)]); }
}

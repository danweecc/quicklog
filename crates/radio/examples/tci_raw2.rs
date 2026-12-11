//! Raw TCI: after ready, send one command and print every reply mentioning "speed".
use std::time::{Duration, Instant};
use tungstenite::Message;
fn main() {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    let s = std::net::TcpStream::connect("127.0.0.1:40001").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let (mut ws, _) = tungstenite::client("ws://127.0.0.1:40001/", s).unwrap();
    let t = Instant::now();
    let mut sent = false;
    while t.elapsed() < Duration::from_secs(4) {
        if !sent && !cmd.is_empty() && t.elapsed() > Duration::from_millis(1200) {
            ws.send(Message::text(cmd.clone())).unwrap();
            println!("{:>5}ms > {cmd}", t.elapsed().as_millis());
            sent = true;
        }
        if let Ok(Message::Text(txt)) = ws.read() {
            for m in txt.as_str().split(';').filter(|m| m.contains("speed") || m.contains("rit") || m.starts_with("vfo:0,0") || *m == "ready") {
                println!("{:>5}ms < {m}", t.elapsed().as_millis());
                if m == "ready" && false {
                    ws.send(Message::text(cmd.clone())).unwrap();
                    println!("{:>5}ms > {cmd}", t.elapsed().as_millis());
                    sent = true;
                }
            }
        }
    }
}

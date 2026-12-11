//! Read-only TCI check: connect, print radio state for a few seconds. Sends nothing that changes the radio.
//! cargo run -p radio --example tci_probe -- 127.0.0.1:40001
use std::sync::Arc;
use std::time::{Duration, Instant};
fn main() {
    let addr = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:40001".into());
    let c = radio::tci::TciClient::start(&addr, Arc::new(|| {}));
    let t = Instant::now();
    let mut last = String::new();
    while t.elapsed() < Duration::from_secs(8) {
        let s = c.snapshot();
        let line = format!("{:>5}ms connected={} status='{}' device='{}' vfoA={} vfoB={} mode={} ptt={} cw_wpm={} smeter={:?}",
            t.elapsed().as_millis(), s.connected, s.status, s.device, s.vfo_a_hz, s.vfo_b_hz, s.mode, s.ptt, s.cw_speed_wpm, s.smeter_dbm);
        if line[8..] != last { println!("{line}"); last = line[8..].to_string(); }
        std::thread::sleep(Duration::from_millis(200));
    }
}

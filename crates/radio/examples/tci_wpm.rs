//! Live check of two-way CW speed: set WPM, read it back, restore. No transmission.
use radio::tci::{Command, TciClient};
use std::sync::Arc;
use std::time::{Duration, Instant};
fn wait<F: Fn(&radio::RadioState) -> bool>(c: &TciClient, f: F) -> radio::RadioState {
    let t = Instant::now();
    loop {
        let s = c.snapshot();
        if f(&s) || t.elapsed() > Duration::from_secs(5) { return s; }
        std::thread::sleep(Duration::from_millis(50));
    }
}
fn main() {
    let c = TciClient::start("127.0.0.1:40001", Arc::new(|| {}));
    let s = wait(&c, |s| s.connected && s.cw_speed_wpm > 0);
    let orig = s.cw_speed_wpm;
    println!("radio speed now {orig} wpm");
    c.send(Command::SetCwSpeed(orig + 1));
    std::thread::sleep(Duration::from_millis(800));
    // Read back from a second, independent connection to prove the radio changed.
    let c2 = TciClient::start("127.0.0.1:40001", Arc::new(|| {}));
    let s2 = wait(&c2, |s| s.connected && s.cw_speed_wpm > 0);
    println!("radio reports {} wpm after setting {}", s2.cw_speed_wpm, orig + 1);
    c.send(Command::SetCwSpeed(orig));
    std::thread::sleep(Duration::from_millis(800));
    let c3 = TciClient::start("127.0.0.1:40001", Arc::new(|| {}));
    let s3 = wait(&c3, |s| s.connected && s.cw_speed_wpm > 0);
    println!("restored: radio reports {} wpm", s3.cw_speed_wpm);
}

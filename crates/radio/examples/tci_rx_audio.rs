//! Receive-only check of per-receiver audio: asks for each receiver's audio in turn
//! through TciClient (audio_start/audio_stop only) and prints frames and level.
//!
//! cargo run --release -p radio --example tci_rx_audio -- [address] [seconds per receiver]
use radio::tci::{Command, TciClient};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let addr = a.get(1).cloned().unwrap_or("127.0.0.1:40001".into());
    let secs: u64 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(4);
    let c = TciClient::start(&addr, Arc::new(|| {}));
    let t0 = Instant::now();
    while !c.snapshot().connected && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let s = c.snapshot();
    println!("trx_count {} rx {:?}", s.trx_count, s.rx);
    let (tx, rx) = crossbeam_channel::bounded(4096);
    for n in 0..s.receivers() {
        c.send(Command::AudioStart(tx.clone(), n));
        std::thread::sleep(Duration::from_millis(300));
        while rx.try_recv().is_ok() {}
        let t = Instant::now();
        let (mut frames, mut samples, mut sq) = (0usize, 0usize, 0f64);
        let mut rate = 0;
        while t.elapsed() < Duration::from_secs(secs) {
            if let Ok(f) = rx.recv_timeout(Duration::from_millis(200)) {
                frames += 1;
                samples += f.samples.len();
                rate = f.rate;
                sq += f.samples.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
            }
        }
        let db = 10.0 * (sq / samples.max(1) as f64).max(1e-12).log10();
        let off = if c.snapshot().rx_off(n) { " (switched off)" } else { "" };
        println!("RX{}{off}: {frames} frames, {samples} samples at {rate} Hz, level {db:.1} dBFS", n + 1);
    }
    c.send(Command::AudioStop);
    std::thread::sleep(Duration::from_millis(300));
}

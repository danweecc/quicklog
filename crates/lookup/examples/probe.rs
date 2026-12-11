//! Manual check: look up one callsign using QuickLog's saved credentials.
//! cargo run -p lookup --example probe -- VK9XY
use std::sync::Arc;
fn main() {
    let call = std::env::args().nth(1).unwrap_or_else(|| "W1AW".into());
    let p = dirs_path().join("settings.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let creds: lookup::Credentials = serde_json::from_value(v["lookups"].clone()).unwrap();
    let tmp = std::env::temp_dir().join("ql_probe_cache.json");
    let s = lookup::LookupService::start(creds, tmp, Arc::new(|| {}));
    let t = std::time::Instant::now();
    s.request(&call);
    match s.replies.recv_timeout(std::time::Duration::from_secs(20)) {
        Ok(lookup::Reply::Found(i)) => println!("{:?} in {:?}: {} / {} / {} via {}", call, t.elapsed(), i.name, i.qth, i.grid, i.source),
        other => println!("{other:?}"),
    }
}
fn dirs_path() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("QuickLog")
}

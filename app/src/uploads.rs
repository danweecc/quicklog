//! Uploads to QRZ.com logbook (HTTP API) and LoTW (via the installed TQSL).
//!
//! Runs on its own thread. Picks QSOs whose upload status for a service is not "Yes"
//! (and that are on/after the configured start date), uploads them, then marks them as
//! sent so the change also reaches the shared server log. Duplicates reported by the
//! service count as already uploaded.

use crate::app::journal;
use crate::settings::{data_dir, Uploads};
use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use logcore::worked::WorkedIndex;
use logcore::{Qso, Store};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub enum Cmd {
    /// A QSO was just logged (real-time mode waits a little, then uploads).
    Logged,
    /// Upload now (idle trigger, "Upload now" button, or closing).
    Now,
    Configure(Uploads),
    Shutdown,
}

pub enum Event {
    Status(String),
    Changed { log: Vec<Qso>, worked: WorkedIndex, summary: String },
}

pub struct UploadHandle {
    tx: Sender<Cmd>,
    pub events: Receiver<Event>,
}

impl UploadHandle {
    pub fn start(cfg: Uploads, notify: Arc<dyn Fn() + Send + Sync>) -> UploadHandle {
        let (tx, rx) = unbounded();
        let (etx, erx) = unbounded();
        std::thread::Builder::new()
            .name("uploads".into())
            .spawn(move || worker(cfg, rx, etx, notify))
            .expect("spawn uploads");
        UploadHandle { tx, events: erx }
    }
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

impl Drop for UploadHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

const REALTIME_DELAY: Duration = Duration::from_secs(20);
const LOTW_MIN_GAP: Duration = Duration::from_secs(300);

fn worker(mut cfg: Uploads, rx: Receiver<Cmd>, tx: Sender<Event>, notify: Arc<dyn Fn() + Send + Sync>) {
    let send = |e: Event| {
        let _ = tx.send(e);
        notify();
    };
    let mut due: Option<Instant> = None;
    let mut last_lotw: Option<Instant> = None;
    let mut qrz_backoff_until: Option<Instant> = None;
    loop {
        let wait = due.map(|d| d.saturating_duration_since(Instant::now())).unwrap_or(Duration::from_secs(3600));
        match rx.recv_timeout(wait) {
            Ok(Cmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Cmd::Configure(c)) => {
                cfg = c;
                continue;
            }
            Ok(Cmd::Logged) => {
                if cfg.realtime && due.is_none() {
                    due = Some(Instant::now() + REALTIME_DELAY);
                }
                continue;
            }
            Ok(Cmd::Now) => due = Some(Instant::now()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if due.map(|d| Instant::now() < d).unwrap_or(true) {
            continue;
        }
        due = None;
        if !(cfg.qrz_enabled || cfg.lotw_enabled) {
            continue;
        }
        match run_once(&cfg, &mut last_lotw, &mut qrz_backoff_until, false, &send) {
            Ok(Some(ch)) => send(ch),
            Ok(None) => {}
            Err(e) => {
                journal(&format!("upload error: {e:#}"));
                send(Event::Status(format!("Uploads: {e}")));
            }
        }
    }
}

/// QSOs waiting for `service`, on/after the start date, oldest first.
pub fn pending(store: &Store, service: &str, from: &str) -> anyhow::Result<Vec<Qso>> {
    let from = chrono::NaiveDate::parse_from_str(from.trim(), "%Y-%m-%d").ok();
    let mut v: Vec<Qso> = store
        .pending_upload(service)?
        .into_iter()
        .filter(|q| from.map(|d| q.start.date() >= d).unwrap_or(true))
        .filter(|q| !q.call.is_empty() && !q.band.is_empty())
        .collect();
    v.sort_by_key(|q| q.start);
    Ok(v)
}

/// Mark QSOs as uploaded to `service` today, and queue the change for the server log.
fn mark_sent(store: &mut Store, ids: &[i64], service: &str) -> anyhow::Result<()> {
    let today = chrono::Utc::now().format("%Y-%m-%dT00:00:00Z").to_string();
    for id in ids {
        if let Some(mut q) = store.get(*id)? {
            let c = q.confirmation_mut(service);
            c.sent = "Yes".into();
            c.sent_date = Some(today.clone());
            if c.via.is_empty() {
                c.via = "Electronic".into();
            }
            if q.legacy_id.is_some() {
                store.edit_server_qso(&q)?;
            } else {
                store.update(&q)?;
            }
        }
    }
    Ok(())
}

/// One upload pass. `closing` = app is exiting (QRZ gets a time budget; LoTW gap ignored).
pub fn run_once(
    cfg: &Uploads,
    last_lotw: &mut Option<Instant>,
    qrz_backoff_until: &mut Option<Instant>,
    closing: bool,
    send: &dyn Fn(Event),
) -> anyhow::Result<Option<Event>> {
    let mut store = Store::open(data_dir().join("log.sqlite"))?;
    let mut notes = Vec::new();
    let started = Instant::now();

    if cfg.qrz_enabled && !cfg.qrz_api_key.trim().is_empty() && qrz_backoff_until.map(|t| Instant::now() >= t).unwrap_or(true) {
        let todo = pending(&store, "QRZCOM", &cfg.from_date)?;
        let (mut ok, mut dup, mut failed) = (Vec::new(), Vec::new(), 0);
        for (i, q) in todo.iter().enumerate() {
            if closing && started.elapsed() > Duration::from_secs(25) {
                break;
            }
            if i > 0 {
                std::thread::sleep(Duration::from_millis(1100)); // stay well under QRZ's rate limits
            }
            send(Event::Status(format!("Uploading to QRZ.com: {}/{}", i + 1, todo.len())));
            match qrz_insert(&cfg.qrz_api_key, q) {
                Ok(QrzResult::Added) => ok.push(q.id.unwrap()),
                Ok(QrzResult::Duplicate) => dup.push(q.id.unwrap()),
                Ok(QrzResult::RateLimited) => {
                    *qrz_backoff_until = Some(Instant::now() + Duration::from_secs(600));
                    notes.push("QRZ.com asked us to slow down; retrying in 10 min".to_string());
                    break;
                }
                Err(e) => {
                    failed += 1;
                    journal(&format!("QRZ upload failed for {} {}: {e}", q.call, q.start));
                    if failed >= 3 {
                        notes.push(format!("QRZ.com: stopped after errors ({e})"));
                        break;
                    }
                }
            }
        }
        mark_sent(&mut store, &ok, "QRZCOM")?;
        mark_sent(&mut store, &dup, "QRZCOM")?;
        if !ok.is_empty() || !dup.is_empty() {
            journal(&format!("QRZ upload: {} added, {} already there", ok.len(), dup.len()));
            notes.push(format!("QRZ.com {} sent{}", ok.len(), if dup.is_empty() { String::new() } else { format!(" ({} already there)", dup.len()) }));
        }
    }

    if cfg.lotw_enabled && (closing || last_lotw.map(|t| t.elapsed() >= LOTW_MIN_GAP).unwrap_or(true)) {
        let todo = pending(&store, "LOTW", &cfg.from_date)?;
        if !todo.is_empty() {
            *last_lotw = Some(Instant::now());
            send(Event::Status(format!("Signing and uploading {} QSOs to LoTW…", todo.len())));
            match tqsl_upload(cfg, &todo, true) {
                Ok(outcome) => {
                    let ids: Vec<i64> = todo.iter().filter_map(|q| q.id).collect();
                    mark_sent(&mut store, &ids, "LOTW")?;
                    journal(&format!("LoTW upload: {} QSOs ({outcome})", ids.len()));
                    notes.push(format!("LoTW {} sent", ids.len()));
                }
                Err(e) => {
                    journal(&format!("LoTW upload failed: {e:#}"));
                    notes.push(format!("LoTW failed: {e}"));
                }
            }
        }
    }

    let summary = if notes.is_empty() { "Uploads: nothing waiting".to_string() } else { format!("Uploads: {}", notes.join(", ")) };
    let log = store.load_all()?;
    let worked = WorkedIndex::build(&log);
    Ok(Some(Event::Changed { log, worked, summary }))
}

#[derive(Debug, PartialEq)]
pub enum QrzResult {
    Added,
    Duplicate,
    RateLimited,
}

fn qrz_post(fields: &[(&str, &str)]) -> anyhow::Result<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("QuickLog/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut resp = agent.post("https://logbook.qrz.com/api").send_form(fields.iter().copied())?;
    Ok(resp.body_mut().read_to_string()?)
}

fn qrz_field<'a>(resp: &'a str, key: &str) -> &'a str {
    resp.split('&').find_map(|kv| kv.strip_prefix(&format!("{key}="))).unwrap_or("")
}

/// Upload one QSO to the QRZ.com logbook.
pub fn qrz_insert(key: &str, q: &Qso) -> anyhow::Result<QrzResult> {
    let adif = logcore::adif::record(q);
    let resp = qrz_post(&[("KEY", key.trim()), ("ACTION", "INSERT"), ("ADIF", &adif)])?;
    match qrz_field(&resp, "RESULT") {
        "OK" | "REPLACE" => Ok(QrzResult::Added),
        _ => {
            let reason = qrz_field(&resp, "REASON").replace('+', " ");
            let r = reason.to_ascii_lowercase();
            if r.contains("duplicate") {
                Ok(QrzResult::Duplicate)
            } else if r.contains("rate") || r.contains("too many") {
                Ok(QrzResult::RateLimited)
            } else {
                anyhow::bail!("{}", if reason.is_empty() { resp.trim().to_string() } else { reason })
            }
        }
    }
}

/// Read-only check of a QRZ logbook API key.
pub fn qrz_status(key: &str) -> String {
    match qrz_post(&[("KEY", key.trim()), ("ACTION", "STATUS")]) {
        Ok(r) if qrz_field(&r, "RESULT") == "OK" => {
            let owner = qrz_field(&r, "CALLSIGN");
            let count = qrz_field(&r, "COUNT");
            format!("QRZ.com key OK{}{}", if owner.is_empty() { String::new() } else { format!(" for {owner}") }, if count.is_empty() { String::new() } else { format!(", {count} QSOs in that logbook") })
        }
        Ok(r) => format!("QRZ.com refused the key: {}", qrz_field(&r, "REASON").replace('+', " ")),
        Err(e) => format!("Could not reach QRZ.com: {e}"),
    }
}

/// The program to run for a "TQSL program" setting. On the Mac people often pick the
/// app bundle (/Applications/TrustedQSL/tqsl.app), which is a folder and can't be run
/// directly, so use the executable inside it. Any other path is used as given.
fn tqsl_program(path: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(path.trim());
    let is_bundle = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")) && p.is_dir();
    if !is_bundle {
        return p.to_path_buf();
    }
    let macos = p.join("Contents").join("MacOS");
    let stem = p.file_stem().map(|s| s.to_os_string()).unwrap_or_default();
    for name in [stem, "tqsl".into()] {
        let exe = macos.join(&name);
        if exe.is_file() {
            return exe;
        }
    }
    p.to_path_buf()
}

/// Sign the QSOs with TQSL and (if `upload`) send them to LoTW.
/// With `upload = false` it only signs to a local file, which tests the certificate,
/// station location and password without sending anything.
pub fn tqsl_upload(cfg: &Uploads, qsos: &[Qso], upload: bool) -> anyhow::Result<String> {
    let dir = data_dir().join("lotw");
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let adi = dir.join(format!("upload-{stamp}.adi"));
    std::fs::write(&adi, logcore::adif::write_all(qsos))?;
    let mut cmd = std::process::Command::new(tqsl_program(&cfg.tqsl_path));
    cmd.arg("-x").arg("-d").arg("-q").arg("-l").arg(&cfg.lotw_station);
    let signed = dir.join(format!("test-{stamp}.tq8"));
    if upload {
        cmd.arg("-u").arg("-a").arg("compliant");
    } else {
        cmd.arg("-a").arg("all").arg("-o").arg(&signed);
    }
    if !cfg.tqsl_password.is_empty() {
        cmd.arg("-p").arg(&cfg.tqsl_password);
    }
    cmd.arg(&adi);
    // Keep what TQSL says: exit code 8 alone can't tell "all already on LoTW" from
    // "nothing could be signed" (expired certificate, QSO outside its date range).
    let out_path = dir.join(format!("upload-{stamp}.log"));
    let out = std::fs::File::create(&out_path)?;
    cmd.stdout(out.try_clone()?).stderr(out);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("could not start TQSL ({}): {e}", cfg.tqsl_path))?;
    let t = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if t.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            anyhow::bail!("TQSL did not finish within 3 minutes");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let code = status.code().unwrap_or(-1);
    let said = std::fs::read_to_string(&out_path).unwrap_or_default();
    if let Some(why) = tqsl_problem(&said) {
        anyhow::bail!("{why}");
    }
    if !upload {
        // A test only passes if TQSL really produced the signed file.
        return match code {
            0 if signed.is_file() => Ok("signed".into()),
            0 | 8 | 9 => anyhow::bail!("TQSL signed nothing{}", last_line(&said)),
            c => anyhow::bail!("TQSL exit code {c}{}", last_line(&said)),
        };
    }
    // TQSL exit codes: 0 ok, 8 all duplicates, 9 some duplicates — all fine for us
    // (an 8 caused by a certificate problem was caught above).
    match code {
        0 => Ok("accepted".into()),
        8 => Ok("all were already on LoTW".into()),
        9 => Ok("some were already on LoTW".into()),
        1 => anyhow::bail!("cancelled in TQSL"),
        2 => anyhow::bail!("rejected by LoTW"),
        3 => anyhow::bail!("unexpected response from LoTW"),
        4 | 5 => anyhow::bail!("TQSL error (certificate, password or station location '{}')", cfg.lotw_station),
        6 | 7 => anyhow::bail!("TQSL could not read or write its files"),
        10 => anyhow::bail!("TQSL command problem"),
        11 => anyhow::bail!("could not connect to LoTW"),
        c => anyhow::bail!("TQSL exit code {c}"),
    }
}

/// A reason from TQSL's output that nothing was signed, if it gave one.
fn tqsl_problem(said: &str) -> Option<String> {
    let lower = said.to_ascii_lowercase();
    if lower.contains("no valid callsign certificate") {
        let line = said.lines().find(|l| l.to_ascii_lowercase().contains("no valid callsign certificate")).unwrap_or("").trim();
        return Some(format!("{line} The certificate may have expired, or the QSO dates are outside it. Renew it in TQSL (Callsign Certificates)."));
    }
    if lower.contains("signing aborted") {
        return Some(format!("TQSL aborted signing{}", last_line(said)));
    }
    None
}

/// ": <TQSL's last line>" for an error message, or nothing.
fn last_line(said: &str) -> String {
    said.lines().map(str::trim).filter(|l| !l.is_empty()).last().map(|l| format!(": {l}")).unwrap_or_default()
}

/// Test TQSL without uploading: sign one dummy QSO to a local file.
pub fn tqsl_test(cfg: &Uploads) -> String {
    let q = Qso {
        // A real-looking call: TQSL refuses "TEST" as an invalid callsign. The test only
        // signs to a local file, so nothing is ever sent for this QSO.
        call: "W1AW".into(),
        start: chrono::Utc::now().naive_utc(),
        band: "20m".into(),
        mode: "CW".into(),
        freq_khz: Some(14025.0),
        ..Default::default()
    };
    match tqsl_upload(cfg, &[q], false) {
        Ok(_) => format!("TQSL OK: signed a test QSO with station location '{}' (nothing uploaded)", cfg.lotw_station),
        Err(e) => format!("TQSL test failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tqsl_output_problems() {
        let expired = "TQSL Version 2.8.7\nThere are no valid callsign certificates for callsign 9V1ZV in entity SINGAPORE.\nSigning aborted.\nNo records output\nFinal Status: No QSOs to upload(8)\n";
        assert!(tqsl_problem(expired).unwrap().contains("no valid callsign certificates for callsign 9V1ZV"));
        assert!(tqsl_problem("Final Status: Success(0)\n").is_none());
        assert_eq!(last_line("a\nFinal Status: Success(0)\n\n"), ": Final Status: Success(0)");
    }
    #[test]
    fn tqsl_program_resolves_app_bundle() {
        let dir = std::env::temp_dir().join(format!("ql-tqsl-{}", std::process::id()));
        let app = dir.join("tqsl.app");
        let exe = app.join("Contents").join("MacOS").join("tqsl");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(tqsl_program(app.to_str().unwrap()), exe);
        assert_eq!(tqsl_program(&format!("{}/", app.display())), exe);
        assert_eq!(tqsl_program(exe.to_str().unwrap()), exe);
        let win = r"C:\Program Files (x86)\TrustedQSL\tqsl.exe";
        assert_eq!(tqsl_program(win), std::path::PathBuf::from(win));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn qrz_response_parsing() {
        assert_eq!(qrz_field("RESULT=OK&LOGID=123&COUNT=1", "LOGID"), "123");
        assert_eq!(qrz_field("RESULT=FAIL&REASON=Unable+to+add+QSO+to+database:+duplicate", "REASON"), "Unable+to+add+QSO+to+database:+duplicate");
    }
}

#[cfg(test)]
mod probe {
    //! QL_UPLOAD_PROBE=1 cargo test -p quicklog probe -- --nocapture
    //! Read-only QRZ key check and a TQSL sign-to-file test. Uploads nothing.
    #[test]
    fn probe_credentials() {
        if std::env::var("QL_UPLOAD_PROBE").is_err() {
            return;
        }
        std::env::set_var("QUICKLOG_DATA", std::env::temp_dir().join("quicklog-probe"));
        let u = crate::settings::uploads_from_log4om().expect("Log4OM config");
        println!("station location: {:?}, tqsl: {}", u.lotw_station, u.tqsl_path);
        println!("{}", super::qrz_status(&u.qrz_api_key));
        println!("{}", super::tqsl_test(&u));
    }
}

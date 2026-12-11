//! Background callsign lookups (QRZ.com XML, HamQTH) with an on-disk cache.
//! Read-only: these services are only queried, never written to.

use crossbeam_channel::{unbounded, Receiver, Sender};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CallInfo {
    pub call: String,
    pub name: String,
    pub qth: String,
    pub country: String,
    pub grid: String,
    pub state: String,
    pub county: String,
    pub email: String,
    pub qsl_via: String,
    pub lotw: bool,
    pub eqsl: bool,
    pub image_url: String,
    pub source: String,
    /// Unix seconds when fetched.
    pub fetched: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Credentials {
    pub qrz_user: String,
    pub qrz_password: String,
    pub hamqth_user: String,
    pub hamqth_password: String,
}

impl Credentials {
    pub fn any(&self) -> bool {
        !(self.qrz_user.is_empty() || self.qrz_password.is_empty()) || !(self.hamqth_user.is_empty() || self.hamqth_password.is_empty())
    }
}

#[derive(Clone, Debug)]
pub enum Reply {
    Found(CallInfo),
    NotFound(String),
    Error(String, String),
}

enum Req {
    Lookup(String),
    SetCredentials(Credentials),
    Shutdown,
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

pub struct LookupService {
    tx: Sender<Req>,
    pub replies: Receiver<Reply>,
    cache: Arc<Mutex<HashMap<String, CallInfo>>>,
}

const CACHE_DAYS: u64 = 30;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl LookupService {
    pub fn start(creds: Credentials, cache_file: PathBuf, notify: Notify) -> LookupService {
        let cache: HashMap<String, CallInfo> = std::fs::read_to_string(&cache_file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let cache = Arc::new(Mutex::new(cache));
        let (tx, rx) = unbounded::<Req>();
        let (rtx, rrx) = unbounded::<Reply>();
        let c2 = cache.clone();
        thread::Builder::new()
            .name("lookup".into())
            .spawn(move || worker(creds, rx, rtx, c2, cache_file, notify))
            .expect("spawn lookup");
        LookupService { tx, replies: rrx, cache }
    }

    /// Cached answer, if fresh. Instant.
    pub fn cached(&self, call: &str) -> Option<CallInfo> {
        let c = self.cache.lock().ok()?;
        c.get(&call.to_ascii_uppercase()).filter(|i| now() - i.fetched < CACHE_DAYS * 86400).cloned()
    }

    /// Queue an online lookup (answer arrives on `replies`).
    pub fn request(&self, call: &str) {
        let _ = self.tx.send(Req::Lookup(call.trim().to_ascii_uppercase()));
    }

    pub fn set_credentials(&self, c: Credentials) {
        let _ = self.tx.send(Req::SetCredentials(c));
    }
}

impl Drop for LookupService {
    fn drop(&mut self) {
        let _ = self.tx.send(Req::Shutdown);
    }
}

struct Sessions {
    agent: ureq::Agent,
    qrz_key: Option<String>,
    hamqth_id: Option<String>,
}

fn worker(
    mut creds: Credentials,
    rx: Receiver<Req>,
    tx: Sender<Reply>,
    cache: Arc<Mutex<HashMap<String, CallInfo>>>,
    cache_file: PathBuf,
    notify: Notify,
) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .user_agent(concat!("QuickLog/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut s = Sessions { agent, qrz_key: None, hamqth_id: None };
    let mut dirty = 0;
    // Calls not found online recently: answered at once instead of asking again.
    let mut misses: HashMap<String, SystemTime> = HashMap::new();
    while let Ok(req) = rx.recv() {
        let call = match req {
            Req::Shutdown => break,
            Req::SetCredentials(c) => {
                creds = c;
                s.qrz_key = None;
                s.hamqth_id = None;
                misses.clear();
                continue;
            }
            Req::Lookup(c) => c,
        };
        // Skip queued duplicates: only the most recent request matters while typing.
        if rx.len() > 0 {
            continue;
        }
        if misses.get(&call).and_then(|t| t.elapsed().ok()).map(|d| d < Duration::from_secs(3600)).unwrap_or(false) {
            let _ = tx.send(Reply::NotFound(call));
            notify();
            continue;
        }
        let reply = lookup(&mut s, &creds, &call);
        if let Reply::NotFound(c) = &reply {
            misses.insert(c.clone(), SystemTime::now());
        }
        if let Reply::Found(info) = &reply {
            if let Ok(mut c) = cache.lock() {
                c.insert(call.clone(), info.clone());
            }
            dirty += 1;
            if dirty >= 1 {
                save(&cache, &cache_file);
                dirty = 0;
            }
        }
        let _ = tx.send(reply);
        notify();
    }
    save(&cache, &cache_file);
}

fn save(cache: &Arc<Mutex<HashMap<String, CallInfo>>>, file: &PathBuf) {
    if let Ok(c) = cache.lock() {
        if let Ok(t) = serde_json::to_string(&*c) {
            let tmp = file.with_extension("tmp");
            if std::fs::write(&tmp, t).is_ok() {
                let _ = std::fs::rename(tmp, file);
            }
        }
    }
}

fn lookup(s: &mut Sessions, c: &Credentials, call: &str) -> Reply {
    let mut errors = Vec::new();
    if !c.qrz_user.is_empty() && !c.qrz_password.is_empty() {
        match qrz(s, c, call) {
            Ok(Some(i)) => return Reply::Found(i),
            Ok(None) => errors.push("QRZ: not found".to_string()),
            Err(e) => errors.push(format!("QRZ: {e}")),
        }
    }
    if !c.hamqth_user.is_empty() && !c.hamqth_password.is_empty() {
        match hamqth(s, c, call) {
            Ok(Some(i)) => return Reply::Found(i),
            Ok(None) => errors.push("HamQTH: not found".into()),
            Err(e) => errors.push(format!("HamQTH: {e}")),
        }
    }
    if errors.iter().all(|e| e.ends_with("not found")) {
        Reply::NotFound(call.to_string())
    } else {
        Reply::Error(call.to_string(), errors.join("; "))
    }
}

fn get(agent: &ureq::Agent, url: &str, query: &[(&str, &str)]) -> Result<String, String> {
    let mut r = agent.get(url);
    for (k, v) in query {
        r = r.query(*k, *v);
    }
    r.call().map_err(|e| e.to_string())?.body_mut().read_to_string().map_err(|e| e.to_string())
}

/// First `<tag>value</tag>` in a flat XML document (namespaces ignored).
pub fn tag(xml: &str, name: &str) -> String {
    let open = format!("<{name}>");
    let Some(a) = xml.find(&open) else { return String::new() };
    let rest = &xml[a + open.len()..];
    let Some(b) = rest.find(&format!("</{name}>")) else { return String::new() };
    unescape(rest[..b].trim())
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

const QRZ_URL: &str = "https://xmldata.qrz.com/xml/current/";

fn qrz(s: &mut Sessions, c: &Credentials, call: &str) -> Result<Option<CallInfo>, String> {
    for attempt in 0..2 {
        if s.qrz_key.is_none() {
            let x = get(&s.agent, QRZ_URL, &[("username", &c.qrz_user), ("password", &c.qrz_password), ("agent", "QuickLog")])?;
            let key = tag(&x, "Key");
            if key.is_empty() {
                return Err(nonempty(tag(&x, "Error"), "login failed"));
            }
            s.qrz_key = Some(key);
        }
        let key = s.qrz_key.clone().unwrap();
        let x = get(&s.agent, QRZ_URL, &[("s", &key), ("callsign", call)])?;
        let err = tag(&x, "Error");
        if !err.is_empty() {
            if err.contains("Not found") {
                return Ok(None);
            }
            if attempt == 0 && (err.contains("Session Timeout") || err.contains("Invalid session")) {
                s.qrz_key = None;
                continue;
            }
            return Err(err);
        }
        let cs = x.find("<Callsign>").map(|i| &x[i..]).unwrap_or("");
        if cs.is_empty() {
            return Ok(None);
        }
        let fname = tag(cs, "fname");
        let name = tag(cs, "name");
        return Ok(Some(CallInfo {
            call: nonempty(tag(cs, "call"), call),
            name: format!("{fname} {name}").trim().to_string(),
            qth: tag(cs, "addr2"),
            country: tag(cs, "country"),
            grid: tag(cs, "grid"),
            state: tag(cs, "state"),
            county: tag(cs, "county"),
            email: tag(cs, "email"),
            qsl_via: tag(cs, "qslmgr"),
            lotw: tag(cs, "lotw") == "1",
            eqsl: tag(cs, "eqsl") == "1",
            image_url: tag(cs, "image"),
            source: "QRZ.com".into(),
            fetched: now(),
        }));
    }
    Err("session expired".into())
}

const HAMQTH_URL: &str = "https://www.hamqth.com/xml.php";

fn hamqth(s: &mut Sessions, c: &Credentials, call: &str) -> Result<Option<CallInfo>, String> {
    for attempt in 0..2 {
        if s.hamqth_id.is_none() {
            let x = get(&s.agent, HAMQTH_URL, &[("u", &c.hamqth_user), ("p", &c.hamqth_password)])?;
            let id = tag(&x, "session_id");
            if id.is_empty() {
                return Err(nonempty(tag(&x, "error"), "login failed"));
            }
            s.hamqth_id = Some(id);
        }
        let id = s.hamqth_id.clone().unwrap();
        let x = get(&s.agent, HAMQTH_URL, &[("id", &id), ("callsign", call), ("prg", "QuickLog")])?;
        let err = tag(&x, "error");
        if !err.is_empty() {
            if err.contains("not found") {
                return Ok(None);
            }
            if attempt == 0 && err.contains("Session") {
                s.hamqth_id = None;
                continue;
            }
            return Err(err);
        }
        let name = nonempty(tag(&x, "adr_name"), &tag(&x, "nick"));
        return Ok(Some(CallInfo {
            call: nonempty(tag(&x, "callsign").to_ascii_uppercase(), call),
            name,
            qth: nonempty(tag(&x, "adr_city"), &tag(&x, "qth")),
            country: tag(&x, "country"),
            grid: tag(&x, "grid"),
            state: tag(&x, "us_state"),
            county: tag(&x, "us_county"),
            email: tag(&x, "email"),
            qsl_via: tag(&x, "qsl_via"),
            lotw: tag(&x, "lotw") == "Y",
            eqsl: tag(&x, "eqsl") == "Y",
            image_url: tag(&x, "picture"),
            source: "HamQTH".into(),
            fetched: now(),
        }));
    }
    Err("session expired".into())
}

/// Worth an online lookup: the main part of the call (the longest piece between
/// slashes) has letters, digits, and ends in a letter. Skips half-typed calls
/// like "9V1" or "JA" so the service isn't asked for every keystroke pause.
pub fn looks_complete(call: &str) -> bool {
    let base = call.split('/').max_by_key(|p| p.len()).unwrap_or("");
    base.len() >= 3
        && base.chars().all(|c| c.is_ascii_alphanumeric())
        && base.chars().any(|c| c.is_ascii_digit())
        && base.chars().last().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
}

fn nonempty(a: String, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else {
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xml_tags() {
        let x = r#"<?xml version="1.0"?><QRZDatabase><Callsign><call>VK9XY</call><fname>Gregg</fname><name>Marco &amp; Co</name><grid>OH29tm</grid></Callsign><Session><Key>abc</Key></Session></QRZDatabase>"#;
        assert_eq!(tag(x, "call"), "VK9XY");
        assert_eq!(tag(x, "name"), "Marco & Co");
        assert_eq!(tag(x, "Key"), "abc");
        assert_eq!(tag(x, "missing"), "");
    }
    #[test]
    fn complete_calls() {
        for c in ["9V1ZV", "W1AW", "VK9XY/7", "DL/9V1ZV", "JA1ABC/P", "3D2AG"] {
            assert!(looks_complete(c), "{c}");
        }
        for c in ["9V1", "JA", "W1", "VK9X-", "DL/9V1"] {
            assert!(!looks_complete(c), "{c}");
        }
    }
}

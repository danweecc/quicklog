//! Super Check Partial: the MASTER.SCP list of active contest callsigns
//! (supercheckpartial.com). Shows known calls containing what's typed, and near
//! misses (one character different) to catch busted calls.

use crate::settings::data_dir;
use std::path::PathBuf;
use std::time::Duration;

pub const URL: &str = "http://www.supercheckpartial.com/MASTER.SCP";

#[derive(Default)]
pub struct Scp {
    calls: Vec<String>,
}

pub fn path() -> PathBuf {
    data_dir().join("refdata").join("MASTER.SCP")
}

impl Scp {
    pub fn parse(text: &str) -> Scp {
        let mut calls: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('!'))
            .map(|l| l.to_ascii_uppercase())
            .collect();
        calls.sort();
        calls.dedup();
        Scp { calls }
    }

    pub fn load() -> Scp {
        Scp::parse(&std::fs::read_to_string(path()).unwrap_or_default())
    }

    pub fn len(&self) -> usize {
        self.calls.len()
    }

    pub fn contains(&self, call: &str) -> bool {
        self.calls.binary_search(&call.to_ascii_uppercase()).is_ok()
    }

    /// Known calls containing the typed text (at least 2 characters), up to `max`.
    pub fn partial(&self, part: &str, max: usize) -> Vec<&str> {
        let p = part.trim().to_ascii_uppercase();
        if p.len() < 2 {
            return vec![];
        }
        self.calls.iter().filter(|c| c.contains(&p)).take(max).map(|s| s.as_str()).collect()
    }

    /// Known calls one edit away (substitution, insertion or deletion), up to `max`.
    pub fn near(&self, call: &str, max: usize) -> Vec<&str> {
        let c = call.trim().to_ascii_uppercase();
        if c.len() < 3 {
            return vec![];
        }
        self.calls
            .iter()
            .filter(|k| k.len().abs_diff(c.len()) <= 1 && **k != c && one_edit(k.as_bytes(), c.as_bytes()))
            .take(max)
            .map(|s| s.as_str())
            .collect()
    }
}

fn one_edit(a: &[u8], b: &[u8]) -> bool {
    if a.len() == b.len() {
        return a.iter().zip(b).filter(|(x, y)| x != y).count() == 1;
    }
    let (s, l) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let mut i = 0;
    while i < s.len() && s[i] == l[i] {
        i += 1;
    }
    s[i..] == l[i + 1..]
}

/// Refresh MASTER.SCP if it's missing or over a week old. Returns the new list if downloaded.
pub fn refresh_if_old() -> Option<Scp> {
    let p = path();
    let old = std::fs::metadata(&p)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().unwrap_or_default() > Duration::from_secs(7 * 86400))
        .unwrap_or(true);
    if !old {
        return None;
    }
    let text = ureq::get(URL).call().ok()?.body_mut().read_to_string().ok()?;
    let scp = Scp::parse(&text);
    if scp.len() < 10_000 {
        return None; // not a real SCP file
    }
    let _ = std::fs::create_dir_all(p.parent()?);
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, text).ok()?;
    std::fs::rename(tmp, &p).ok()?;
    Some(scp)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks() {
        let s = Scp::parse("!!Order\n# x\nJA1ABC\nJA1ABD\nK1ABC\nW1AW\n9V1ZV\n");
        assert_eq!(s.len(), 5);
        assert!(s.contains("ja1abc"));
        assert_eq!(s.partial("1AB", 10), vec!["JA1ABC", "JA1ABD", "K1ABC"]);
        assert_eq!(s.near("JA1ABX", 10), vec!["JA1ABC", "JA1ABD"]);
        assert_eq!(s.near("W1AWW", 10), vec!["W1AW"]);
        assert!(s.near("JA1ABC", 10).contains(&"JA1ABD"));
    }
}

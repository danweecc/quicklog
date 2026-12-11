//! Callsign → DXCC entity resolution from the AD1C "cty_wt_mod.dat" file
//! (country-files.com), which carries `# ADIF nnn` entity numbers.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub name: String,
    pub dxcc: u32,
    pub cqz: u32,
    pub ituz: u32,
    pub cont: String,
    pub lat: f64,
    /// East positive (the file stores west positive; converted on load).
    pub lon: f64,
    pub primary_prefix: String,
}

#[derive(Clone, Debug)]
struct Hit {
    entity: usize,
    cqz: Option<u32>,
    ituz: Option<u32>,
    cont: Option<String>,
}

#[derive(Default)]
pub struct CountryDb {
    entities: Vec<Entity>,
    exact: HashMap<String, Hit>,
    prefix: HashMap<String, Hit>,
    max_prefix_len: usize,
}

impl CountryDb {
    pub fn parse(text: &str) -> CountryDb {
        let mut db = CountryDb::default();
        let mut adif: Option<u32> = None;
        let mut dxcc_names: HashMap<u32, String> = HashMap::new();
        let mut cur: Option<usize> = None;
        let mut star = Vec::new();
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            if let Some(rest) = t.strip_prefix("# ADIF") {
                adif = rest.trim().parse().ok();
                continue;
            }
            if t.starts_with('#') {
                continue;
            }
            if !line.starts_with(char::is_whitespace) {
                // entity header
                let f: Vec<&str> = line.split(':').map(str::trim).collect();
                if f.len() < 8 {
                    continue;
                }
                let pfx = f[7].to_string();
                let e = Entity {
                    name: f[0].to_string(),
                    dxcc: adif.take().unwrap_or(0),
                    cqz: f[1].parse().unwrap_or(0),
                    ituz: f[2].parse().unwrap_or(0),
                    cont: f[3].to_string(),
                    lat: f[4].parse().unwrap_or(0.0),
                    lon: -f[5].parse::<f64>().unwrap_or(0.0),
                    primary_prefix: pfx.trim_start_matches('*').to_string(),
                };
                if pfx.starts_with('*') {
                    star.push(db.entities.len());
                } else {
                    dxcc_names.entry(e.dxcc).or_insert_with(|| e.name.clone());
                }
                db.entities.push(e);
                cur = Some(db.entities.len() - 1);
                continue;
            }
            let Some(ei) = cur else { continue };
            for tok in t.trim_end_matches(';').split(',') {
                let tok = tok.trim();
                if tok.is_empty() {
                    continue;
                }
                let (body, hit) = parse_token(tok, ei);
                if let Some(call) = body.strip_prefix('=') {
                    db.exact.insert(call.to_string(), hit);
                } else {
                    db.max_prefix_len = db.max_prefix_len.max(body.len());
                    db.prefix.insert(body, hit);
                }
            }
        }
        // WAE-only entities (Sicily, Shetland...) report their parent DXCC name.
        for i in star {
            if let Some(n) = dxcc_names.get(&db.entities[i].dxcc) {
                db.entities[i].name = n.clone();
            }
        }
        db
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Resolve a callsign. Maritime/aeronautical mobile (/MM, /AM) has no entity.
    pub fn lookup(&self, call: &str) -> Option<Entity> {
        let call = call.trim().to_ascii_uppercase();
        if call.is_empty() {
            return None;
        }
        if let Some(h) = self.exact.get(&call) {
            return Some(self.apply(h));
        }
        let key = self.effective_prefix_source(&call)?;
        if let Some(h) = self.exact.get(&key) {
            return Some(self.apply(h));
        }
        let max = key.len().min(self.max_prefix_len);
        for n in (1..=max).rev() {
            if let Some(h) = self.prefix.get(&key[..n]) {
                return Some(self.apply(h));
            }
        }
        None
    }

    fn apply(&self, h: &Hit) -> Entity {
        let mut e = self.entities[h.entity].clone();
        if let Some(z) = h.cqz {
            e.cqz = z;
        }
        if let Some(z) = h.ituz {
            e.ituz = z;
        }
        if let Some(c) = &h.cont {
            e.cont = c.clone();
        }
        e
    }

    /// For portable calls pick the part that decides the entity.
    fn effective_prefix_source(&self, call: &str) -> Option<String> {
        if !call.contains('/') {
            return Some(call.to_string());
        }
        let parts: Vec<&str> = call.split('/').filter(|p| !p.is_empty()).collect();
        let ignorable = |p: &str| matches!(p, "P" | "M" | "QRP" | "A" | "B" | "LH" | "J" | "R" | "T") || p.chars().all(|c| c.is_ascii_digit());
        if parts.iter().any(|p| *p == "MM" || *p == "AM") {
            return None;
        }
        let rel: Vec<&str> = parts.iter().copied().filter(|p| !ignorable(p)).collect();
        match rel.len() {
            0 => Some(parts[0].to_string()),
            1 => Some(rel[0].to_string()),
            _ => {
                // Shorter part is the location prefix (e.g. 9V/JA1ABC, JA1ABC/VK9X).
                let (a, b) = (rel[0], rel[1]);
                Some(if a.len() < b.len() { a } else { b }.to_string())
            }
        }
    }
}

/// Split "=K1ABC(5)[8]{NA}<..>~..~" into body and overrides.
fn parse_token(tok: &str, entity: usize) -> (String, Hit) {
    let mut body = String::new();
    let mut hit = Hit { entity, cqz: None, ituz: None, cont: None };
    let mut chars = tok.chars().peekable();
    while let Some(c) = chars.next() {
        let close = match c {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            '<' => '>',
            '~' => '~',
            _ => {
                body.push(c);
                continue;
            }
        };
        let mut v = String::new();
        for d in chars.by_ref() {
            if d == close {
                break;
            }
            v.push(d);
        }
        match c {
            '(' => hit.cqz = v.parse().ok(),
            '[' => hit.ituz = v.parse().ok(),
            '{' => hit.cont = Some(v),
            _ => {}
        }
    }
    (body, hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = "# ADIF 381\nSingapore:                28:  54:  AS:    1.37:  -103.78:    -8.0:  9V:\n    9V,S6;\n\
# ADIF 35\nChristmas Island:         29:  54:  OC:  -10.50:  -105.63:    -7.0:  VK9X:\n    VK9X,=VK9AA(30)[55];\n\
# ADIF 248\nItaly:                    15:  28:  EU:   42.82:   -12.58:    -1.0:  I:\n    I;\n\
# ADIF 248\nSicily:                   15:  28:  EU:   37.50:   -14.00:    -1.0:  *IT9:\n    IT9;\n\
# ADIF 291\nUnited States:            05:  08:  NA:   37.53:    91.67:     5.0:  K:\n    K,W,N;\n";

    #[test]
    fn resolve() {
        let db = CountryDb::parse(SAMPLE);
        assert_eq!(db.len(), 5);
        let e = db.lookup("9V1ZV").unwrap();
        assert_eq!((e.dxcc, e.cqz, e.ituz, e.cont.as_str()), (381, 28, 54, "AS"));
        assert!((e.lon - 103.78).abs() < 0.01);
        assert_eq!(db.lookup("VK9XY").unwrap().dxcc, 35);
        assert_eq!(db.lookup("VK9AA").unwrap().cqz, 30);
        assert_eq!(db.lookup("IT9ABC").unwrap().name, "Italy");
        assert_eq!(db.lookup("W1AW/VK9X").unwrap().dxcc, 35);
        assert_eq!(db.lookup("9V/W1AW").unwrap().dxcc, 381);
        assert_eq!(db.lookup("W1AW/P").unwrap().dxcc, 291);
        assert_eq!(db.lookup("W1AW/MM"), None);
        assert_eq!(db.lookup("ZZZ"), None);
    }
}

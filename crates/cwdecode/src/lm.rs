//! A character language model of QSO text, for the soft decoder's beam search.
//!
//! The decoder hears Morse one character at a time; on a weak signal several readings fit
//! the keying almost equally well (`cq` and `gq`, `5nn` and `5nt`). This model says how
//! likely each character is after the ones before it in the language of the air: calls,
//! RST, names and places, contest exchanges, the usual abbreviations. The beam search adds
//! its score to each character it ends, so of the readings that fit the keying, the one
//! that reads as a QSO wins.
//!
//! It is an n-gram model over characters (Witten-Bell smoothing, a share of every
//! distribution kept uniform so that text it has never seen, garble or another language,
//! is still read). It is trained at first use on text made by [`corpus`], which writes
//! QSOs of many kinds with made-up calls: no recording the bench scores is in it.

use crate::gen::Rng;
use crate::morse::TABLE;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Symbols: 0 is the space, then the characters of the Morse table in order.
pub const V: usize = TABLE.len() + 1;
/// Characters of context (the model is of order `ORDER + 1`).
pub const ORDER: usize = 6;
const BITS: u32 = 6;

pub fn sym(c: char) -> u8 {
    if c == ' ' {
        return 0;
    }
    TABLE.iter().position(|(t, _)| *t == c).map(|i| i as u8 + 1).unwrap_or(0)
}

/// History after `c`: the last characters, newest in the low bits.
#[inline]
pub fn push(hist: u64, c: char) -> u64 {
    (hist << BITS) | sym(c) as u64
}

/// The newest `k` characters of a history, tagged with `k`.
#[inline]
fn ctx(hist: u64, k: usize) -> u64 {
    let m = if k == 0 { 0 } else { (1u64 << (BITS as usize * k)) - 1 };
    (hist & m) | ((k as u64) << 60)
}

/// History at the start of the text: spaces.
pub const START: u64 = 0;

pub struct Model {
    /// For each context (tagged with its length): the characters seen after it and how
    /// often.
    counts: HashMap<u64, Vec<(u8, u32)>>,
    /// Share of each distribution that is uniform.
    floor: f32,
}

impl Model {
    pub fn train(text: &str, floor: f32) -> Model {
        let mut c: HashMap<u64, HashMap<u8, u32>> = HashMap::new();
        let mut hist = START;
        for ch in text.chars() {
            let s = sym(ch);
            if s == 0 && ch != ' ' {
                continue;
            }
            for k in 0..=ORDER {
                *c.entry(ctx(hist, k)).or_default().entry(s).or_default() += 1;
            }
            hist = (hist << BITS) | s as u64;
        }
        let counts = c.into_iter().map(|(k, m)| (k, m.into_iter().collect())).collect();
        Model { counts, floor }
    }

    /// ln P(next | history) for every symbol.
    pub fn dist(&self, hist: u64) -> [f32; V] {
        let mut p = [1.0 / V as f32; V];
        for k in 0..=ORDER {
            let Some(seen) = self.counts.get(&ctx(hist, k)) else { break };
            let total: u32 = seen.iter().map(|x| x.1).sum();
            let types = seen.len() as f32;
            let lam = total as f32 / (total as f32 + types);
            for v in p.iter_mut() {
                *v *= 1.0 - lam;
            }
            for &(s, n) in seen {
                p[s as usize] += lam * n as f32 / total as f32;
            }
        }
        let mut out = [0.0; V];
        for i in 0..V {
            out[i] = ((1.0 - self.floor) * p[i] + self.floor / V as f32).ln();
        }
        out
    }
}

static MODEL: OnceLock<Model> = OnceLock::new();

/// The model trained on [`corpus`] (made at first use, about a second).
pub fn model() -> &'static Model {
    MODEL.get_or_init(|| Model::train(&corpus(&mut Rng::new(4242), 60000), crate::knob("LM_FLOOR", 0.05)))
}

/// Per-decoder memo of distributions by history (the beam asks for the same few often).
#[derive(Default)]
pub struct Memo {
    map: HashMap<u64, [f32; V]>,
}

impl Memo {
    #[inline]
    pub fn ln_p(&mut self, hist: u64, c: char) -> f32 {
        let key = hist & ((1u64 << (BITS as usize * ORDER)) - 1);
        if self.map.len() > 200_000 {
            self.map.clear();
        }
        let d = self.map.entry(key).or_insert_with(|| model().dist(key));
        d[sym(c) as usize]
    }
}

// ---- The corpus: QSOs of many kinds, with made-up calls. ----

const PFX: &[&str] = &[
    // Europe, weighted by repetition.
    "dl", "dl", "dl", "dk", "dj", "do", "db", "df", "dh", "g", "g", "m", "2e", "gw", "gm", "gi", "f", "f", "i", "i", "iz", "ik", "iw",
    "ea", "ea", "ec", "eb", "ct", "cu", "pa", "pd", "pe", "on", "oo", "oz", "sm", "sa", "sk", "la", "lb", "oh", "oh", "es", "yl", "ly",
    "sp", "sp", "sq", "so", "ok", "ok", "ol", "om", "ha", "hg", "yo", "yo", "lz", "lz", "yu", "yt", "e7", "9a", "s5", "s5", "oe", "oe",
    "hb", "hb9", "hb9", "ua", "ua", "rw", "rn", "rk", "r", "ra", "rz", "ur", "ur", "ut", "uy", "us", "ux", "eu", "ew", "er", "4x",
    "4z", "sv", "sv", "sx", "5b", "ta", "ym", "e2", "9h", "ei", "ey", "tf", "oy", "z3", "za", "lx", "ly", "4o", "t7", "3a", "c3", "hv",
    // Elsewhere.
    "k", "k", "w", "w", "n", "aa", "ab", "kd", "kb", "wa", "wb", "ve", "va", "vk", "zl", "ja", "ja", "jh", "jf", "jr", "7k", "hl", "ds",
    "bv", "ba", "bg", "bh", "bd", "by", "du", "dv", "yb", "yc", "yd", "9v1", "9m2", "9m6", "hs", "e2", "xv", "vu", "vu2", "a6", "a7",
    "a4", "hz", "7x", "cn", "su", "zs", "5h", "5z", "9j", "lu", "py", "pu", "pp", "ce", "cx", "hk", "yv", "oa", "xe", "kp4", "kh6",
    "kl7", "vp2", "j3", "8p", "zf", "v5", "v51", "ex", "un", "4l", "ek", "ey", "ua9", "rv9", "ua0", "r9", "ap", "s2", "4s", "8q",
];

pub fn callsign(rng: &mut Rng) -> String {
    let mut c = rng.pick(PFX).to_string();
    if !c.chars().last().unwrap().is_ascii_digit() {
        c.push((b'0' + (rng.uniform() * 10.0) as u8) as char);
    }
    let n = match rng.uniform() {
        x if x < 0.12 => 1,
        x if x < 0.47 => 2,
        x if x < 0.97 => 3,
        _ => 4,
    };
    for _ in 0..n {
        c.push((b'a' + (rng.uniform() * 26.0) as u8) as char);
    }
    match rng.uniform() {
        x if x < 0.03 => c.push_str("/p"),
        x if x < 0.04 => c.push_str("/qrp"),
        x if x < 0.05 => c.push_str("/m"),
        x if x < 0.06 => c = format!("{}/{c}", rng.pick(&["dl", "f", "ea8", "sv9", "oh0", "9a", "i", "ct3"])),
        _ => {}
    }
    c
}

const NAMES: &[&str] = &[
    "john", "bob", "mike", "tom", "dave", "peter", "hans", "klaus", "jurgen", "wolf", "uwe", "rolf", "dieter", "gerd", "frank",
    "andy", "steve", "chris", "paul", "jim", "bill", "joe", "ken", "dan", "daniel", "fred", "ed", "al", "art", "ron", "rick",
    "jean", "pierre", "michel", "alain", "luc", "marco", "luigi", "paolo", "franco", "gianni", "carlo", "jose", "juan", "pepe",
    "manuel", "antonio", "luis", "jan", "piet", "kees", "lars", "olle", "erik", "bo", "jari", "timo", "kari", "jacek", "marek",
    "adam", "piotr", "jiri", "pavel", "petr", "ivan", "igor", "sergey", "alex", "vlad", "oleg", "yuri", "victor", "nick",
    "george", "kostas", "masa", "taka", "hiro", "ken", "yoshi", "li", "wang", "lee", "kim", "joko", "budi", "anan", "tony",
    "ray", "max", "felix", "emil", "zoltan", "laci", "imre", "mihai", "dan", "ion", "vasile", "boris", "dimitar", "zoran",
    "branko", "goran", "ante", "milan", "jure", "andrej", "ali", "mehmet", "mo", "sam", "ben", "tim", "rob", "phil", "nigel",
];

const QTHS: &[&str] = &[
    "berlin", "hamburg", "munich", "koeln", "bonn", "dresden", "london", "leeds", "york", "paris", "lyon", "nice", "roma",
    "milano", "torino", "napoli", "madrid", "sevilla", "valencia", "lisbon", "porto", "amsterdam", "utrecht", "brussels", "gent",
    "copenhagen", "stockholm", "oslo", "bergen", "helsinki", "tallinn", "riga", "vilnius", "warsaw", "krakow", "praha", "brno",
    "wien", "graz", "zurich", "bern", "budapest", "bucharest", "sofia", "varna", "beograd", "zagreb", "ljubljana", "athens",
    "moscow", "kiev", "minsk", "kazan", "tokyo", "osaka", "seoul", "taipei", "manila", "jakarta", "singapore", "bangkok",
    "sydney", "perth", "auckland", "boston", "ohio", "texas", "nr munich", "nr paris", "nr london", "jo31", "jn58", "io91", "km18",
];

const RIGS: &[&str] = &[
    "ic7300", "ic7610", "ic705", "ic7851", "ft991a", "ftdx10", "ftdx101mp", "ft891", "ft710", "ts590sg", "ts890s", "k3", "k4", "kx3",
    "k2", "flex 6600", "sunsdr2dx", "anan", "ft817", "ic7100", "homebrew", "qcx", "ic9700",
];
const ANTS: &[&str] = &[
    "dipole", "inv v", "vert", "gp", "yagi", "3el yagi", "5el yagi", "hexbeam", "loop", "efhw", "windom", "lw", "wire", "spiderbeam",
    "steppir", "delta loop", "2el quad", "g5rv",
];

fn rst(rng: &mut Rng) -> String {
    let r = rng.pick(&["5", "5", "5", "4", "3"]).to_string();
    let s = rng.pick(&["9", "9", "9", "8", "7", "6", "5", "4", "3"]).to_string();
    let t = if rng.uniform() < 0.3 { "nn".to_string() } else { "9".to_string() };
    if rng.uniform() < 0.5 && s == "9" { format!("{r}{t}") } else { format!("{r}{s}9") }
}

fn rep(rng: &mut Rng, w: &str, lo: usize, hi: usize) -> String {
    let n = lo + (rng.uniform() * (hi - lo + 1) as f64) as usize;
    vec![w; n.min(hi)].join(" ")
}

/// One over.
fn over(rng: &mut Rng, me: &str, him: &str) -> String {
    let name = rng.pick(NAMES).to_string();
    let qth = rng.pick(QTHS).to_string();
    let g = rng.pick(&["gm", "ga", "ge", "gd", "hi"]).to_string();
    let end = rng.pick(&["k", "kn", "(", "+ k", "+", "bk", "~", "pse k", "pse kn", "("]).to_string();
    let r = rst(rng);
    let nr = format!("{}", 1 + (rng.uniform() * 1500.0) as u32);
    let zone = rng.pick(&["14", "15", "16", "20", "28", "3", "4", "5", "25", "26", "27", "29"]).to_string();
    match (rng.uniform() * 26.0) as u32 {
        0 => format!("{} de {} {} {}", rep(rng, "cq", 2, 4), rep(rng, me, 2, 3), if rng.uniform() < 0.5 { "pse" } else { "" }, end),
        1 => format!("cq cq cq de {me} {me} {me} k"),
        2 => format!("cq dx cq dx de {me} {me} k"),
        3 => format!("cq test {me} {me}"),
        4 => format!("test {me} {me}"),
        5 => format!("{me} test"),
        6 => format!("{him} 5nn {zone}"),
        7 => format!("{him} 5nn {nr}"),
        8 => format!("tu {me}"),
        9 => format!("tu 5nn {zone}"),
        10 => format!("{him} {}", rep(rng, me, 1, 2)),
        11 => format!("{him} de {me} {me} {end}"),
        12 => format!("{him} de {me} {g} es tnx fer call ur rst {r} {r} name {name} {name} qth {qth} {qth} hw? {him} de {me} {end}"),
        13 => format!("r r {g} {name} tnx fer rprt ur {r} name {name} qth {qth} {end}"),
        14 => format!("{him} de {me} = rig {} pwr {}w ant {} = wx {} temp {}c = {end}", rng.pick(RIGS), rng.pick(&["100", "5", "50", "400", "10"]), rng.pick(ANTS), rng.pick(&["sunny", "cloudy", "rain", "snow", "fb", "cold", "hot", "wet"]), (rng.uniform() * 35.0) as u32),
        15 => format!("tnx fer nice qso {name} hpe cuagn 73 es gl {him} de {me} >"),
        16 => format!("r tnx {name} 73 tu {}", rng.pick(&[">", "> e e", "ee", "73"])),
        17 => format!("qsl via {}", rng.pick(&["lotw", "buro", "eqsl", "direct", "lotw es buro", "clublog"])),
        18 => format!("{} {}", rng.pick(&["qrl?", "qrl", "?", "agn?", "nr?", "call?", "pse agn", "qrz?", "cl?"]), rng.pick(&["", "", "de", me])),
        19 => format!("ur {r} {r} in {qth} op {name} {name} hw cpy?"),
        20 => format!("{me} {me}"),
        21 => format!("{him} tu {r}"),
        22 => format!("{} de {me} {me} {end}", rep(rng, "cq", 1, 3)),
        23 => format!("{him} r {r} 73 tu"),
        24 => format!("fb {name} dr om ur sigs {} hr", rng.pick(&["fb", "solid", "weak", "qsb", "loud", "599"])),
        _ => format!("{} {me} {}", rng.pick(&["dx", "cq", "de", "qrz"]), rng.pick(&["up", "up 1", "up 2", "", "k"])),
    }
}

/// `n` overs, in QSOs between pairs of made-up stations.
pub fn corpus(rng: &mut Rng, n: usize) -> String {
    let mut out = String::new();
    let (mut me, mut him) = (callsign(rng), callsign(rng));
    for i in 0..n {
        if i % 6 == 0 {
            me = callsign(rng);
            him = callsign(rng);
        }
        if rng.uniform() < 0.5 {
            std::mem::swap(&mut me, &mut him);
        }
        let o = over(rng, &me, &him);
        out.push_str(&o.split_whitespace().collect::<Vec<_>>().join(" "));
        out.push(' ');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn score(s: &str) -> f32 {
        let m = model();
        let mut h = START;
        let mut t = 0.0;
        for c in s.chars() {
            t += m.dist(h)[sym(c) as usize];
            h = push(h, c);
        }
        t
    }
    #[test]
    fn prefers_qso_text() {
        assert!(score("cq cq de ") > score("gq kq de "));
        assert!(score("5nn tu ") > score("5nt tu "));
        assert!(score("tnx fer call ") > score("tnx fer cetl "));
    }
}

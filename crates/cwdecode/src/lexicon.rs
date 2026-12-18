//! The word dictionary both decoders read by: QSO words and callsigns (Super Check
//! Partial). A word earns a bonus only when a word gap ends it (`de` is not rewarded
//! inside `dead`), scaled by its length (single letters earn nothing, so noise doesn't read
//! as "e t e"); a word with letters that isn't known costs a penalty, a lighter one when
//! it is shaped like a callsign (rare calls are not all in the list). Each character that
//! keeps the word a prefix of a known one gets a little credit ahead, taken back if the
//! word leaves the dictionary.


/// Words of a CW QSO (besides calls).
pub const QSO_WORDS: &[&str] = &[
    "559", "579", "589", "599", "5nn", "72", "73", "88", "=", "?", "abt", "agn", "and", "ant", "at", "best", "bk", "bureau", "buro", "c", "call", "cfm",
    "copy", "cpi", "cpy", "cq", "cul", "de", "dipole", "dr", "dx", "em", "eqsl", "es", "fb", "fer", "fine", "for", "ga", "ge", "gl", "gm", "gn", "here",
    "hi", "hpe", "hr", "hw", "hw?", "in", "is", "k", "kn", "lotw", "my", "name", "nr", "ok", "om", "on", "op", "pse", "pwr", "qrm", "qrn", "qrp", "qrq",
    "qrs", "qrz", "qsb", "qsl", "qso", "qth", "r", "rig", "rr", "rrr", "rst", "sk", "sri", "temp", "test", "the", "tks", "tnx", "to", "tu", "up",
    "ur", "vert", "via", "vy", "w", "watts", "wx", "yagi", "yl",
    // Weather, sent in most QSOs.
    "clear", "cloudy", "cold", "fog", "hot", "rain", "rainy", "snow", "sunny", "warm", "wind", "windy",
];

/// Letters beyond the first that earn the whole word bonus.
const SHORT: f32 = 3.0;

/// A trie of words, each end with its weight.
#[derive(Clone, Default)]
pub struct Trie {
    kids: Vec<Vec<(u8, u32)>>,
    /// The word's share of the bonus at a node where one ends; negative: none ends there.
    w: Vec<f32>,
}

impl Trie {
    pub fn new() -> Trie {
        Trie { kids: vec![Vec::new()], w: vec![-1.0] }
    }

    /// Adds `word` (lower case) with `weight` (added to its weight if it is there already).
    pub fn add(&mut self, word: &str, weight: f32) {
        let mut n = 0usize;
        for c in word.bytes() {
            n = match self.child(n as u32, c) {
                Some(m) => m as usize,
                None => {
                    self.kids.push(Vec::new());
                    self.w.push(-1.0);
                    let m = self.kids.len() - 1;
                    self.kids[n].push((c, m as u32));
                    m
                }
            };
        }
        self.w[n] = if self.w[n] >= 0.0 { self.w[n] + weight } else { weight };
    }

    #[inline]
    pub fn child(&self, n: u32, c: u8) -> Option<u32> {
        self.kids[n as usize].iter().find(|k| k.0 == c).map(|k| k.1)
    }

    /// The weight of the word ending at `n`, if one does.
    #[inline]
    pub fn word(&self, n: u32) -> Option<f32> {
        let w = self.w[n as usize];
        (w >= 0.0).then_some(w)
    }

    pub fn len(&self) -> usize {
        self.kids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kids.len() <= 1
    }
}

/// The share of the word bonus a word of this many characters earns.
pub fn length_weight(word: &str) -> f32 {
    ((word.chars().count() as f32 - 1.0) / SHORT).clamp(0.0, 1.0)
}

/// QSO words and calls.
pub struct Lexicon {
    pub trie: Trie,
}

impl Lexicon {
    /// QSO words and the given calls (any case; `#` and `!` lines of a .SCP file skipped).
    pub fn new<'a>(calls: impl IntoIterator<Item = &'a str>) -> Lexicon {
        let mut trie = Trie::new();
        for w in QSO_WORDS {
            trie.add(w, length_weight(w));
        }
        let mut seen: std::collections::HashSet<String> = QSO_WORDS.iter().map(|s| s.to_string()).collect();
        for c in calls {
            let c = c.trim();
            if c.is_empty() || c.starts_with('#') || c.starts_with('!') || !c.is_ascii() {
                continue;
            }
            let c = c.to_ascii_lowercase();
            if seen.insert(c.clone()) {
                trie.add(&c, length_weight(&c));
            }
        }
        Lexicon { trie }
    }

    /// From a word list file (one per line), or a .SCP file.
    pub fn from_file(path: &std::path::Path) -> std::io::Result<Lexicon> {
        let text = std::fs::read_to_string(path)?;
        Ok(Lexicon::new(text.lines()))
    }
}

/// How a decoder weighs the dictionary.
#[derive(Clone, Copy, Debug)]
pub struct WordParams {
    /// Bonus for a whole known word.
    pub wb: f32,
    /// Penalty for an unknown word with letters, and for one shaped like a callsign.
    pub oov: f32,
    pub oovc: f32,
    /// Credit per character that keeps the word a known prefix.
    pub pb: f32,
    /// Run-together words ("decq"): share of the bonus for a known word that can't go on
    /// and is followed with no gap by the start of another (0 = off).
    pub run: f32,
    /// Bridging a word gap inside a known word (a slow hand-sent pause): share of the bonus
    /// it still gets (0 = off), and the cost of reading a gap as no gap.
    pub br: f32,
    pub brc: f32,
    /// A callsign read twice is learned with this weight for the rest of the line (0 = off).
    pub learn: f32,
}

/// Where a hypothesis is in its current word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordPos {
    /// Trie positions in the dictionary and in the learned words (-1: no word starts so).
    pub tr: i32,
    pub tl: i32,
    /// Look-ahead credit given so far in the word.
    pub acc: f32,
    /// The word has a letter (digit-only words, serials, are never penalised).
    pub letters: bool,
    /// The gap before the word's current letters may be a stray pause inside it.
    pub bridged: bool,
}

impl Default for WordPos {
    fn default() -> Self {
        WordPos { tr: 0, tl: 0, acc: 0.0, letters: false, bridged: false }
    }
}

/// Callsign-shaped: 4-10 letters and digits (and /), at least one of each, ending in a letter.
pub fn call_like(w: &str) -> bool {
    let n = w.chars().count();
    (4..=10).contains(&n)
        && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '/')
        && w.chars().any(|c| c.is_ascii_digit())
        && w.chars().any(|c| c.is_ascii_alphabetic())
        && w.chars().last().is_some_and(|c| c.is_ascii_alphabetic())
}

/// The dictionary as a decoder sees it: the shared word list, words learned in this line,
/// and the weights.
#[derive(Clone)]
pub struct Words {
    pub lex: std::sync::Arc<Lexicon>,
    pub learned: Trie,
    pub p: WordParams,
}

impl Words {
    pub fn new(lex: std::sync::Arc<Lexicon>, p: WordParams) -> Words {
        Words { lex, learned: Trie::new(), p }
    }

    fn base(&self) -> &Trie {
        &self.lex.trie
    }

    fn at(&self, tr: i32, tl: i32) -> Option<f32> {
        let a = if tr >= 0 { self.base().word(tr as u32) } else { None };
        let b = if tl >= 0 { self.learned.word(tl as u32) } else { None };
        match (a, b) {
            (None, None) => None,
            _ => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        }
    }

    fn root(&self, c: u8) -> (i32, i32) {
        (self.base().child(0, c).map_or(-1, |m| m as i32), self.learned.child(0, c).map_or(-1, |m| m as i32))
    }

    fn known_prefix(t: (i32, i32)) -> bool {
        t.0 >= 0 || t.1 >= 0
    }

    /// Score of ending the word at `p` (a word gap follows).
    fn close(&self, p: &WordPos, callish: bool) -> f32 {
        if let Some(w) = self.at(p.tr, p.tl) {
            self.p.wb * w
        } else if p.letters {
            -(if callish { self.p.oovc } else { self.p.oov }) - p.acc
        } else {
            -p.acc
        }
    }

    /// The word state after `c` follows `p`, and the dictionary score for it. `callish`:
    /// when `c` is a word gap, whether the word it ends is shaped like a callsign.
    pub fn step(&self, p: &WordPos, c: char, callish: bool) -> (WordPos, f32) {
        let pp = &self.p;
        if c == ' ' {
            let inside = (p.tr > 0 || p.tl > 0) && self.at(p.tr, p.tl).is_none();
            if pp.br > 0.0 && inside && p.letters && !p.bridged {
                return (WordPos { bridged: true, ..*p }, -pp.brc);
            }
            let v = if p.bridged && self.at(p.tr, p.tl).is_some() { pp.br * pp.wb * self.at(p.tr, p.tl).unwrap() } else { self.close(p, callish) };
            return (WordPos::default(), v);
        }
        let b = c as u8;
        let nt = (
            if p.tr >= 0 { self.base().child(p.tr as u32, b).map_or(-1, |m| m as i32) } else { -1 },
            if p.tl >= 0 { self.learned.child(p.tl as u32, b).map_or(-1, |m| m as i32) } else { -1 },
        );
        let alpha = c.is_ascii_alphabetic();
        if !Self::known_prefix(nt) && p.bridged {
            // The gap was a real word gap after all: close the word before it, start anew.
            let r = self.root(b);
            let k = if Self::known_prefix(r) { pp.pb } else { 0.0 };
            let v = pp.brc + self.close(p, callish) + k;
            return (WordPos { tr: r.0, tl: r.1, acc: k, letters: alpha, bridged: false }, v);
        }
        if !Self::known_prefix(nt) && pp.run > 0.0 && (p.tr > 0 || p.tl > 0) {
            if let Some(w) = self.at(p.tr, p.tl) {
                let r = self.root(b);
                if Self::known_prefix(r) {
                    return (WordPos { tr: r.0, tl: r.1, acc: pp.pb, letters: alpha, bridged: false }, pp.run * pp.wb * w + pp.pb);
                }
            }
        }
        let known = Self::known_prefix(nt);
        let v = if known { pp.pb } else { -p.acc };
        (WordPos { tr: nt.0, tl: nt.1, acc: if known { p.acc + pp.pb } else { 0.0 }, letters: p.letters || alpha, bridged: p.bridged && known }, v)
    }

    pub fn learn(&mut self, word: &str) {
        self.learned.add(word, self.p.learn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn score(w: &Words, text: &str) -> f32 {
        let mut p = WordPos::default();
        let mut s = 0.0;
        let mut word = String::new();
        for c in text.chars() {
            let (q, v) = w.step(&p, c, call_like(&word));
            word = if c == ' ' { String::new() } else { word + &c.to_string() };
            p = q;
            s += v;
        }
        s
    }

    #[test]
    fn qso_words_listed() {
        for w in ["hw?", "cpy", "copy", "tks", "cpi", "name", "op", "es", "is", "gm", "ga", "ge", "gn", "gl", "best", "wx", "dr", "om"] {
            assert!(QSO_WORDS.contains(&w), "{w}");
        }
    }

    #[test]
    fn words_end_at_gaps() {
        let w = Words::new(Arc::new(Lexicon::new(["DL1ABC"])), WordParams { wb: 2.0, oov: 2.0, oovc: 1.0, pb: 0.5, run: 0.0, br: 0.0, brc: 1.0, learn: 2.0 });
        // A known word ending at a gap earns its bonus; inside a longer word it doesn't.
        assert!(score(&w, "de ") > 1.0);
        assert!(score(&w, "dead ") < 0.0);
        // Single letters earn nothing.
        assert_eq!(score(&w, "k "), 0.5);
        assert!(score(&w, "dl1abc ") > score(&w, "dl1abd "));
        // A call-shaped unknown word costs less than another unknown word.
        assert!(score(&w, "dl1abd ") > score(&w, "dlxabd "));
        // Learned calls score like known ones.
        let mut l = w.clone();
        l.learn("hs0edp");
        assert!(score(&l, "hs0edp ") > score(&w, "hs0edp ") + 3.0);
    }
}

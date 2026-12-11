//! Words corrected from where they stand in an over: `gq kq de` at the start of an over is
//! almost surely `cq cq de`, and CQ almost never comes in the middle of one.
//!
//! Each word of the spaced line is compared with the words a QSO is made of (and the calls
//! seen in it) at the level of dits, dahs and letter gaps, so one lost element or a split
//! letter (`mt` for `q`) is a small change. A candidate replaces the decoded word only
//! when what is expected at that place in the over, less the changes it needs, beats the
//! decoded word by a clear margin. Words after NAME, OP, QTH (names, places) are never
//! touched, nor confident words we know, nor our own sending.

use crate::present::Shown;

/// Words a QSO is made of. Prosigns are their runes (`+` AR, `(` KN, `>` SK, `~` BK).
const VOCAB: &[&str] = &[
    "cq", "de", "dx", "test", "up", "yo", "qrz", "k", "kn", "bk", "sk", "ar", "r", "tu", "tnx", "fer", "rst", "ur", "599", "5nn",
    "cuagn", "cul", "hpe", "pse", "qsl", "qso", "gm", "ga", "ge", "gn", "fb", "dr", "om", "hr", "es", "is", "rig", "ant", "pwr",
    "wx", "hw", "73", "gl", "name", "qth", "op", "agn", "rprt", "call", "+", "(", ">", "~", "=",
];

/// Words that end an over.
const ENDS: &[&str] = &["k", "kn", "(", "bk", "~", "sk", ">", "+"];

/// A name or a place follows these: left as it is.
const FREE_AFTER: &[&str] = &["name", "op", "qth", "is"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Slot {
    /// First word of an over.
    Start,
    Middle,
}

fn elements(word: &str) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    for (i, c) in word.chars().enumerate() {
        let (_, p) = crate::morse::TABLE.iter().find(|(ch, _)| *ch == c)?;
        if i > 0 {
            v.push(b'|');
        }
        v.extend(p.bytes());
    }
    Some(v)
}

/// Changes (dits and dahs swapped, lost or added, letters split or merged) between the
/// decoded word and a candidate; a change in a letter decoded with little confidence costs
/// less. `q`: confidence of each decoded letter.
fn distance(decoded: &str, q: &[f32], cand: &str) -> Option<f32> {
    let a = elements(decoded)?;
    let b = elements(cand)?;
    // Which decoded letter each element belongs to.
    let mut owner = Vec::with_capacity(a.len());
    let mut l = 0;
    for &e in &a {
        if e == b'|' {
            l += 1;
        }
        owner.push(l);
    }
    let w = |i: usize| -> f32 {
        let q = q.get(owner[i]).copied().unwrap_or(3.0);
        if q < 1.0 {
            0.5
        } else if q < 3.0 {
            0.8
        } else {
            1.2
        }
    };
    let mut prev: Vec<f32> = (0..=b.len()).map(|j| j as f32).collect();
    let mut cur = vec![0.0f32; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = prev[0] + w(i - 1);
        for j in 1..=b.len() {
            let sub = if a[i - 1] == b[j - 1] { 0.0 } else { w(i - 1) };
            cur[j] = (prev[j] + w(i - 1)).min(cur[j - 1] + 1.0).min(prev[j - 1] + sub);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    Some(prev[b.len()])
}

fn is_call(w: &str) -> bool {
    crate::words::is_call(&w.chars().collect::<Vec<_>>())
}

/// How expected `word` is here: the start of an over or not, after `prev`.
fn prior(word: &str, slot: Slot, prev: &str, known_call: &dyn Fn(&str) -> bool) -> f32 {
    let call = is_call(word);
    let known = call && known_call(&word.to_ascii_uppercase());
    let mut p = if VOCAB.contains(&word) || known {
        0.0
    } else if call {
        -1.5
    } else {
        -3.0
    };
    let prev_call = is_call(prev);
    p += match (prev, word) {
        ("cq", "cq") | ("cq", "de") | ("dx", "de") | ("test", "de") | ("up", "de") => 2.5,
        ("cq", "dx") | ("cq", "test") => 1.5,
        ("tnx", "fer") | ("ur", "rst") | ("rst", "5nn") | ("rst", "599") | ("5nn", "5nn") | ("599", "599") | ("hpe", "cuagn") | ("hpe", "cul") => 2.5,
        ("fer", "call") | ("fer", "qso") | ("fer", "rprt") | ("73", "tu") | ("73", "gl") | ("pse", "k") | ("pse", "agn") | ("ur", "5nn") | ("ur", "599") => 1.5,
        _ => 0.0,
    };
    if prev == "de" && call {
        p += if known { 2.5 } else { 1.5 };
    }
    // A station sends its call twice.
    if call && prev == word {
        p += 3.0;
    }
    if prev_call && word == "de" {
        p += 1.5;
    }
    if word == "cq" {
        p += match (slot, prev) {
            (Slot::Start, _) => 2.0,
            (_, "cq") => 0.0,
            _ => -4.0,
        };
    }
    if slot == Slot::Start && (word == "qrz" || word == "r" || word == "tu" || known) {
        p += 1.0;
    }
    p
}

/// Per changed element, in the units of `prior`.
const PER_CHANGE: f32 = 1.6;
/// A candidate must beat the decoded word by this.
const MARGIN: f32 = 1.5;

/// How many words near the one at `k` (three either side) are surely QSO text: words of
/// the QSO vocabulary or ones the spacer understands wholly, and calls already known (ours,
/// the entry's, ones seen twice) or next to DE. A call-shaped word alone doesn't count:
/// garble makes those (`va2utf`, `t4twte`).
fn recognised_near(words: &[String], k: usize, known_call: &dyn Fn(&str) -> bool) -> usize {
    let lo = k.saturating_sub(3);
    let hi = (k + 4).min(words.len());
    (lo..hi)
        .filter(|&j| j != k)
        .filter(|&j| {
            let w = words[j].as_str();
            if is_call(w) {
                let by_de = (j > 0 && words[j - 1] == "de") || words.get(j + 1).is_some_and(|n| n == "de");
                return by_de || known_call(&w.to_ascii_uppercase());
            }
            VOCAB.contains(&w) || (w.len() >= 2 && crate::words::understood(w, &|_| false) == w.len())
        })
        .count()
}

/// The line with words corrected, and for each corrected word its span (in the returned
/// line) and the word as decoded. `calls`: calls worth trying (ours, the one in the entry,
/// ones seen in the copy); `known_call` takes upper case.
pub fn correct(line: &[(char, Shown)], calls: &[String], known_call: &dyn Fn(&str) -> bool) -> (Vec<(char, Shown)>, Vec<(usize, usize, String)>) {
    let mut out: Vec<(char, Shown)> = Vec::with_capacity(line.len());
    let mut fixed = Vec::new();
    let mut prev = String::new();
    let mut start = true;
    let mut free = false;
    let mut last_tx: Option<bool> = None;
    let known_any = |c: &str| known_call(c) || calls.iter().any(|k| k.eq_ignore_ascii_case(c));
    let words: Vec<String> = line.split(|c| c.0 == ' ').filter(|w| !w.is_empty()).map(|w| w.iter().map(|c| c.0.to_ascii_lowercase()).collect()).collect();
    let mut nth = 0;
    let mut i = 0;
    while i < line.len() {
        if line[i].0 == ' ' {
            out.push(line[i]);
            i += 1;
            continue;
        }
        let s = i;
        while i < line.len() && line[i].0 != ' ' {
            i += 1;
        }
        let word = &line[s..i];
        let text: String = word.iter().map(|c| c.0.to_ascii_lowercase()).collect();
        // In garble (test6: `va2utf ne n e me`) a QSO word is no likelier than any other:
        // correct only among words that are surely QSO text, or to the word next to it.
        let garble = recognised_near(&words, nth, &known_any) < 2;
        nth += 1;
        let tx = word.iter().any(|c| c.1.tx);
        if last_tx.is_some_and(|t| t != tx) {
            start = true;
        }
        last_tx = Some(tx);
        let slot = if start { Slot::Start } else { Slot::Middle };
        let q: Vec<f32> = word.iter().map(|c| c.1.q).collect();
        let mean_q = q.iter().sum::<f32>() / q.len() as f32;
        let mut best: Option<(String, f32)> = None;
        let open = i == line.len(); // still coming in
        // Noise read as letters (little evidence, mostly E, T, I) or a word too short to judge
        // is left alone.
        let skip = tx
            || free
            || open
            || mean_q < 1.0
            || text.chars().filter(|c| matches!(c, 'e' | 't' | 'i')).count() * 2 > text.len()
            || elements(&text).map_or(true, |e| e.len() < 4)
            || word.iter().any(|c| c.1.guess)
            || (VOCAB.contains(&text.as_str()) && mean_q >= 2.0)
            || (is_call(&text) && known_call(&text.to_ascii_uppercase()));
        let known = |c: &str| known_call(c) || calls.iter().any(|k| k.eq_ignore_ascii_case(c));
        let known_call: &dyn Fn(&str) -> bool = &known;
        // A reply starts with R before the call it answers, and its first elements are
        // often lost: one letter there that R's dits and dahs could have been read as.
        let next: String = line[i..].iter().map(|c| c.0).skip_while(|c| *c == ' ').take_while(|c| *c != ' ').collect::<String>().to_ascii_lowercase();
        let roger = slot == Slot::Start
            && !tx
            && !free
            && text.len() == 1
            && matches!(text.as_str(), "g" | "n" | "a" | "k" | "w" | "d" | "e" | "t")
            && is_call(&next)
            && known_call(&next.to_ascii_uppercase());
        if roger {
            best = Some(("r".to_string(), 0.0));
        } else if !skip {
            let here = prior(&text, slot, &prev, known_call);
            let n = elements(&text).map_or(0, |e| e.len());
            for cand in VOCAB.iter().map(|s| s.to_string()).chain(calls.iter().map(|c| c.to_ascii_lowercase())) {
                if cand == text || cand.len() < 2 {
                    continue;
                }
                // In garble, only a word sent twice (`senn 5nn` → `5nn 5nn`).
                if garble && cand != prev && cand != next {
                    continue;
                }
                let Some(d) = distance(&text, &q, &cand) else { continue };
                // At most about one change in three elements.
                if d > (n as f32 / 3.0).max(1.0) {
                    continue;
                }
                let score = prior(&cand, slot, &prev, known_call) - PER_CHANGE * d;
                if score > here + MARGIN && best.as_ref().is_none_or(|b| score > b.1) {
                    best = Some((cand, score));
                }
            }
        }
        let now = match best {
            Some((cand, _)) => {
                let st = Shown { guess: true, alt: None, ..word[0].1 };
                let a = out.len();
                out.extend(cand.chars().map(|c| (c, st)));
                fixed.push((a, out.len(), text.clone()));
                cand
            }
            None => {
                out.extend_from_slice(word);
                text
            }
        };
        free = FREE_AFTER.contains(&now.as_str());
        start = ENDS.contains(&now.as_str());
        prev = now;
    }
    (out, fixed)
}

/// Calls in the line that look like calls and come more than once (a station sends its
/// call twice), for `correct` to try.
pub fn repeated_calls<T>(lines: &[Vec<(char, T)>]) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    for l in lines {
        for (_, _, c) in crate::words::find_calls(l) {
            let c = c.to_ascii_lowercase();
            match seen.iter_mut().find(|s| s.0 == c) {
                Some(s) => s.1 += 1,
                None => seen.push((c, 1)),
            }
        }
    }
    seen.into_iter().filter(|s| s.1 >= 2).map(|s| s.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &str, calls: &[&str]) -> String {
        let line: Vec<(char, Shown)> = s.chars().map(|c| (c, Shown { q: 2.0, ..Default::default() })).collect();
        let calls: Vec<String> = calls.iter().map(|c| c.to_string()).collect();
        let (out, _) = correct(&line, &calls, &|_| false);
        out.iter().map(|c| c.0).collect()
    }

    #[test]
    fn cq_at_the_start() {
        assert_eq!(run("gq kq de ja1abc k e", &[]), "cq cq de ja1abc k e");
        // Not in the middle of an over.
        assert_eq!(run("ur rst 5nn gq x", &[]), "ur rst 5nn gq x");
        // A call seen twice.
        assert_eq!(run("cq de yb1jcd yb1jgd k e", &["yb1jcd"]), "cq de yb1jcd yb1jcd k e");
        // Names are left alone.
        assert_eq!(run("name is gm x", &[]), "name is gm x");
    }

    #[test]
    fn not_in_garble() {
        // test6 (2026-12-07), deep QSB: NE and NS amid garble next to call-shaped garble
        // aren't DE.
        let t = "ioow hw m le va2utf ne n e me t4twte ns ttt";
        assert_eq!(run(t, &[]), t);
        // Among QSO words they still are (test3: CO before DE); and next to the same word
        // sent twice, even in garble (`senn 5nn`).
        assert_eq!(run("cq k k co de sa8ak ba8ak pse k x", &[]), "cq k k cq de sa8ak ba8ak pse k x");
        assert_eq!(run("rt5p yk2zaeb senn 5nn sb x", &[]), "rt5p yk2zaeb 5nn 5nn sb x");
    }

    #[test]
    fn roger_before_a_call() {
        assert_eq!(run("g 9v1zv de jf3bfs k", &["9v1zv"]), "r 9v1zv de jf3bfs k");
        assert_eq!(run("e 9v1zv de jf3bfs k", &["9v1zv"]), "r 9v1zv de jf3bfs k");
        // Not before a call we don't know, nor in the middle of an over.
        assert_eq!(run("g 9v1zv de jf3bfs k", &[]), "g 9v1zv de jf3bfs k");
        assert_eq!(run("ur 5nn g 9v1zv k", &["9v1zv"]), "ur 5nn g 9v1zv k");
    }
}

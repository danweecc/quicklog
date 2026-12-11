//! The neural signal layer's character probabilities (per-frame CTC log-probabilities that
//! `nn/cwnet.py eval ... <dump dir>` writes) decoded with a CTC prefix beam search, with
//! and without the QSO language model (shallow fusion, as in the soft decoder).
//!
//! cargo run --release -p cwdecode --example ctclm -- <data dir> <dump dir> [lm weights..]
//! BEAM=<width> (default 16), LM_BONUS=<per character> (default 0).
use cwdecode::lm;
use cwdecode::score;
use std::collections::HashMap;

/// Python side's alphabet: class k (1..) is ALPHA[k-1]; 0 is the CTC blank.
const ALPHA: &str = " abcdefghijklmnopqrstuvwxyz0123456789/?=+.,-";

fn lse(a: f32, b: f32) -> f32 {
    if a == f32::NEG_INFINITY {
        return b;
    }
    if b == f32::NEG_INFINITY {
        return a;
    }
    let m = a.max(b);
    m + ((a - m).exp() + (b - m).exp()).ln()
}

struct Node {
    parent: u32,
    c: char,
    hist: u64,
    /// Trie position of the current word (-1: not a prefix of any known word).
    tr: i32,
    /// Lexicon look-ahead credit given so far in the current word.
    acc: f32,
    /// Letters in the current word (digit-only words, serials, are never penalised).
    letters: bool,
    /// The word gap before this word's current letters may be a stray pause inside it.
    bridged: bool,
    /// Dictionary score taken on this character.
    wv: f32,
}

/// Word lexicon (QSO words + Super Check Partial calls) as a trie.
#[derive(Clone)]
struct Lex {
    next: Vec<HashMap<char, u32>>,
    end: Vec<bool>,
    /// Share of the word bonus each word earns (by length).
    w: Vec<f32>,
    wb: f32,
    oov: f32,
    pb: f32,
    run: f32,
    /// Bridging a word gap inside a known word (a slow hand-sent pause): share of the word
    /// bonus it still gets (0 = off) and the cost of reading a gap as no gap.
    br: f32,
    brc: f32,
    /// The penalty for an unknown word that looks like a callsign (a rare call).
    oovc: f32,
}

impl Lex {
    /// Add a word (or raise its weight) as learned during the recording.
    fn learn(&mut self, word: &str, weight: f32) {
        let mut n = 0usize;
        for c in word.chars() {
            n = match self.next[n].get(&c) {
                Some(&m) => m as usize,
                None => {
                    self.next.push(HashMap::new());
                    self.end.push(false);
                    self.w.push(0.0);
                    let m = self.next.len() - 1;
                    self.next[n].insert(c, m as u32);
                    m
                }
            };
        }
        self.w[n] = if self.end[n] { self.w[n] + weight } else { weight };
        self.end[n] = true;
    }

    fn load() -> Option<Lex> {
        let path = std::env::var("WORDS").ok()?;
        let mut l = Lex { next: vec![HashMap::new()], end: vec![false], w: vec![0.0], wb: env("WB", 2.0), oov: env("OOV", 2.0), pb: env("PB", 0.3), run: env("RUN", 0.0), br: env("BR", 0.0), brc: env("BRC", 1.0), oovc: 0.0 };
        l.oovc = env("OOVC", l.oov);
        for w in std::fs::read_to_string(path).unwrap().lines() {
            let mut n = 0usize;
            for c in w.trim().chars() {
                n = match l.next[n].get(&c) {
                    Some(&m) => m as usize,
                    None => {
                        l.next.push(HashMap::new());
                        l.end.push(false);
                        let m = l.next.len() - 1;
                        l.next[n].insert(c, m as u32);
                        m
                    }
                };
            }
            l.end[n] = true;
            l.w.resize(l.end.len(), 0.0);
            let len = w.trim().chars().count() as f32;
            l.w[n] = ((len - 1.0) / env("SHORT", 3.0).max(1e-3)).clamp(0.0, 1.0);
        }
        Some(l)
    }
    /// Word state after `c` follows node `p`, and the dictionary score for it.
    fn step(&self, p: &Node, c: char, callish: bool) -> (i32, f32, bool, bool, f32) {
        let root = |c: char| self.next[0].get(&c).map(|&m| m as i32).unwrap_or(-1);
        if c == ' ' {
            if self.br > 0.0 && p.tr > 0 && !self.end[p.tr as usize] && p.letters && !p.bridged {
                return (p.tr, p.acc, p.letters, true, -self.brc);
            }
            let v = if p.bridged && p.tr >= 0 && self.end[p.tr as usize] { self.br * self.wb * self.w[p.tr as usize] } else { self.close(p.tr, p.acc, p.letters, callish) };
            return (0, 0.0, false, false, v);
        }
        let nt = if p.tr >= 0 { self.next[p.tr as usize].get(&c).map(|&m| m as i32).unwrap_or(-1) } else { -1 };
        if nt < 0 && p.bridged {
            // The gap was a real word gap after all: close the word before it, start anew.
            let r = root(c);
            let v = self.brc + self.close(p.tr, p.acc, p.letters, callish) + if r >= 0 { self.pb } else { 0.0 };
            return (r, if r >= 0 { self.pb } else { 0.0 }, c.is_ascii_alphabetic(), false, v);
        }
        if nt < 0 && self.run > 0.0 && p.tr > 0 && self.end[p.tr as usize] && root(c) >= 0 {
            return (root(c), self.pb, c.is_ascii_alphabetic(), false, self.run * self.wb * self.w[p.tr as usize] + self.pb);
        }
        let v = if nt >= 0 { self.pb } else if p.tr >= 0 { -p.acc } else { 0.0 };
        let acc = if nt >= 0 { p.acc + self.pb } else { 0.0 };
        (nt, acc, p.letters || c.is_ascii_alphabetic(), p.bridged && nt >= 0, v)
    }

    /// Score of ending the word at node state (tr, acc, letters).
    fn close(&self, tr: i32, acc: f32, letters: bool, callish: bool) -> f32 {
        if tr >= 0 && self.end[tr as usize] {
            self.wb * self.w[tr as usize] // keep the look-ahead credit, add the word bonus
        } else if letters {
            -(if callish { self.oovc } else { self.oov }) - acc
        } else {
            -acc
        }
    }
}

fn env(k: &str, d: f32) -> f32 {
    std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d)
}

#[derive(Clone, Copy)]
struct St {
    pb: f32,
    pnb: f32,
    lm: f32,
}

fn decode(lp: &[f32], classes: usize, lmw: f32, bonus: f32, beam: usize, memo: &mut lm::Memo, lex: Option<&Lex>) -> String {
    decode_l(lp, classes, lmw, bonus, beam, memo, lex, None).0
}

/// Learning: (every this many frames, weight, wrong calls seeded from the start). A call
/// read twice in the best text so far is added to the dictionary for what follows.
type Learn<'a> = (usize, f32, &'a [String]);

fn path_text(nodes: &[Node], mut id: u32) -> String {
    let mut s = Vec::new();
    while id != 0 {
        s.push(nodes[id as usize].c);
        id = nodes[id as usize].parent;
    }
    s.reverse();
    s.into_iter().collect()
}

fn decode_l(lp: &[f32], classes: usize, lmw: f32, bonus: f32, beam: usize, memo: &mut lm::Memo, lex: Option<&Lex>, learn: Option<Learn>) -> (String, Vec<String>) {
    let mut own: Option<Lex> = None;
    let mut learned: Vec<String> = Vec::new();
    if let (Some(l), Some((_, wt, seed))) = (lex, learn) {
        let mut c = l.clone();
        for w in seed {
            c.learn(w, wt);
        }
        own = Some(c);
    }
    let alpha: Vec<char> = ALPHA.chars().collect();
    let ninf = f32::NEG_INFINITY;
    let mut nodes = vec![Node { parent: 0, c: ' ', hist: lm::START, tr: 0, acc: 0.0, letters: false, bridged: false, wv: 0.0 }];
    let mut child: HashMap<(u32, char), u32> = HashMap::new();
    let mut beams: Vec<(u32, St)> = vec![(0, St { pb: 0.0, pnb: ninf, lm: 0.0 })];
    let frames = lp.len() / classes;
    for t in 0..frames {
        let row = &lp[t * classes..(t + 1) * classes];
        let cand: Vec<usize> = (1..classes).filter(|&k| row[k] > -12.0).collect();
        let mut next: HashMap<u32, St> = HashMap::new();
        for &(id, s) in &beams {
            let tot = lse(s.pb, s.pnb);
            // Blank: same prefix.
            let e = next.entry(id).or_insert(St { pb: ninf, pnb: ninf, lm: s.lm });
            e.pb = lse(e.pb, tot + row[0]);
            let last = if id == 0 { None } else { Some(nodes[id as usize].c) };
            for &k in &cand {
                let c = alpha[k - 1];
                // A space right after a space (or at the start) adds nothing: same prefix.
                if c == ' ' && (id == 0 || last == Some(' ')) {
                    let e = next.entry(id).or_insert(St { pb: ninf, pnb: ninf, lm: s.lm });
                    e.pnb = lse(e.pnb, tot + row[k]);
                    continue;
                }
                if Some(c) == last {
                    // Repeat without a blank: same prefix.
                    let e = next.entry(id).or_insert(St { pb: ninf, pnb: ninf, lm: s.lm });
                    e.pnb = lse(e.pnb, s.pnb + row[k]);
                }
                let nid = *child.entry((id, c)).or_insert_with(|| {
                    let p = &nodes[id as usize];
                    let h = lm::push(p.hist, c);
                    let (tr, acc, letters, bridged, wv) = match own.as_ref().or(lex) {
                        None => (0, 0.0, false, false, 0.0),
                        Some(l) => {
                            // The word that ends if this is a gap: is it shaped like a call?
                            let callish = c == ' ' && {
                                let mut w = Vec::new();
                                let mut k = id;
                                while k != 0 && nodes[k as usize].c != ' ' && w.len() < 12 {
                                    w.push(nodes[k as usize].c);
                                    k = nodes[k as usize].parent;
                                }
                                w.reverse();
                                call_like(&w.into_iter().collect::<String>())
                            };
                            l.step(p, c, callish)
                        }
                    };
                    nodes.push(Node { parent: id, c, hist: h, tr, acc, letters, bridged, wv });
                    (nodes.len() - 1) as u32
                });
                let wv = nodes[nid as usize].wv;
                let add = if Some(c) == last { s.pb } else { tot } + row[k];
                let lmv = wv + if lmw > 0.0 { lmw * (memo.ln_p(nodes[id as usize].hist, c) + (lm::V as f32).ln()) + bonus } else { 0.0 };
                let e = next.entry(nid).or_insert(St { pb: ninf, pnb: ninf, lm: s.lm + lmv });
                e.pnb = lse(e.pnb, add);
            }
        }
        let mut v: Vec<(u32, St)> = next.into_iter().collect();
        v.sort_by(|a, b| (lse(b.1.pb, b.1.pnb) + b.1.lm).partial_cmp(&(lse(a.1.pb, a.1.pnb) + a.1.lm)).unwrap());
        v.truncate(beam);
        beams = v;
        if let (Some(l), Some((seg, wt, _))) = (own.as_mut(), learn) {
            if t > 0 && t % seg == 0 {
                let txt = path_text(&nodes, beams[0].0);
                let mut counts: HashMap<&str, u32> = HashMap::new();
                // The last word may still be growing: leave it out.
                let ws: Vec<&str> = txt.split_whitespace().collect();
                for w in &ws[..ws.len().saturating_sub(1)] {
                    if call_like(w) {
                        *counts.entry(w).or_insert(0) += 1;
                    }
                }
                for (w, c) in counts {
                    if c >= 2 && !learned.iter().any(|x| x == w) {
                        l.learn(w, wt);
                        learned.push(w.to_string());
                    }
                }
            }
        }
    }
    (score::normalize(&path_text(&nodes, beams[0].0)), learned)
}

/// Callsign-shaped: letters and digits (and /), at least one of each, ending in a letter.
fn call_like(w: &str) -> bool {
    let n = w.chars().count();
    (4..=10).contains(&n)
        && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '/')
        && w.chars().any(|c| c.is_ascii_digit())
        && w.chars().any(|c| c.is_ascii_alphabetic())
        && w.chars().last().map_or(false, |c| c.is_ascii_alphabetic())
}

fn read_lp(path: &str) -> Vec<f32> {
    std::fs::read(path).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (data, dump) = (&a[1], &a[2]);
    let weights: Vec<f32> = if a.len() > 3 { a[3..].iter().map(|s| s.parse().unwrap()).collect() } else { vec![0.0, 0.3] };
    let beam: usize = std::env::var("BEAM").ok().and_then(|s| s.parse().ok()).unwrap_or(16);
    let bonus: f32 = std::env::var("LM_BONUS").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let classes = ALPHA.chars().count() + 1;
    let _ = lm::model();
    let lex = Lex::load();
    // (name, kind 0 = bench / 1 = real, snr, overs)
    let mut jobs: Vec<(String, usize, f32, Vec<String>)> = Vec::new();
    for l in std::fs::read_to_string(format!("{data}/bench/index.txt")).unwrap().lines() {
        let f: Vec<&str> = l.split('\t').collect();
        jobs.push((f[0].into(), 0, f[1].parse().unwrap(), vec![f[3].into()]));
    }
    let real = std::fs::read(format!("{data}/real/index.txt")).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    for l in real.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        jobs.push((f[0].into(), 1, 0.0, f[3].split('|').map(score::normalize).collect()));
    }
    let lps: Vec<Vec<f32>> = jobs.iter().map(|j| read_lp(&format!("{dump}/{}.lp", j.0))).collect();
    for &w in &weights {
        let t0 = std::time::Instant::now();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let out = std::sync::Mutex::new(vec![(0usize, 0usize); jobs.len()]);
        std::thread::scope(|sc| {
            for _ in 0..std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) {
                sc.spawn(|| {
                    let mut memo = lm::Memo::default();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(j) = jobs.get(i) else { break };
                        let learn: f32 = env("LEARN", 0.0);
                        let txt = match lex.as_ref() {
                            Some(l) if learn > 0.0 || std::env::var("SEG").is_ok() => {
                                let seed: Vec<String> = if std::env::var("SEED_WRONG").is_ok() && j.1 == 1 {
                                    // A wrong call per signal: a true one with one letter changed.
                                    j.3.iter().flat_map(|o| o.split_whitespace()).filter(|w| call_like(w)).take(1).map(|w| {
                                        let mut c: Vec<char> = w.chars().collect();
                                        let k = c.iter().rposition(|c| c.is_ascii_alphabetic()).unwrap();
                                        c[k] = if c[k] == 'z' { 'a' } else { ((c[k] as u8) + 1) as char };
                                        c.into_iter().collect()
                                    }).collect()
                                } else {
                                    Vec::new()
                                };
                                let (t, learned) = decode_l(&lps[i], classes, w, bonus, beam, &mut memo, Some(l), Some((env("SEG", 250.0) as usize, learn, &seed)));
                                if std::env::var("PRINT").is_ok() && !learned.is_empty() {
                                    println!("{} learned: {}", j.0, learned.join(" "));
                                }
                                t
                            }
                            _ => decode(&lps[i], classes, w, bonus, beam, &mut memo, lex.as_ref()),
                        };
                        if std::env::var("PRINT").is_ok() {
                            println!("{} LM={w}: {txt}", j.0);
                        }
                        let r = if j.1 == 0 {
                            (score::best_match_distance(&j.3[0], &txt), j.3[0].chars().count())
                        } else {
                            score::overs_error(&j.3, &txt)
                        };
                        out.lock().unwrap()[i] = r;
                    }
                });
            }
        });
        let out = out.into_inner().unwrap();
        let mut cells: Vec<(f32, usize, usize)> = Vec::new();
        let (mut re, mut rn) = (0, 0);
        for (j, r) in jobs.iter().zip(&out) {
            if j.1 == 1 {
                re += r.0;
                rn += r.1;
            } else if let Some(c) = cells.iter_mut().find(|c| c.0 == j.2) {
                c.1 += r.0;
                c.2 += r.1;
            } else {
                cells.push((j.2, r.0, r.1));
            }
        }
        print!("LM={w} B={bonus} beam={beam}  SYNTH:");
        let (mut se, mut sn) = (0, 0);
        for c in &cells {
            print!(" {:+}dB {:.4}", c.0, c.1 as f32 / c.2 as f32);
            se += c.1;
            sn += c.2;
        }
        println!("  all {:.4}  REAL: {:.4}  ({:.1} s)", se as f32 / sn as f32, re as f32 / rn as f32, t0.elapsed().as_secs_f32());
    }
}

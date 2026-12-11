//! Reading text from the network's per-frame character probabilities: a CTC prefix beam
//! search with the word dictionary (fed a frame at a time, as frames become final), and
//! the plain best-class path beside it, whose letters say what the network itself heard.

use crate::lexicon::{call_like, WordPos, Words};
use crate::net::{ALPHA, CLASSES};
use std::collections::HashMap;

/// A character of the network's reading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetChar {
    pub c: char,
    /// The network's own probability for it (0: the dictionary or the search supplied it).
    pub q: f32,
    /// Keyed while we were transmitting.
    pub tx: bool,
    /// Network frame (8 ms) it was read at.
    pub frame: usize,
}

struct Node {
    parent: u32,
    c: char,
    wp: WordPos,
    /// Dictionary score taken on this character.
    wv: f32,
    /// Frame where its character's evidence on this path was strongest (when it was read).
    frame: u32,
    peak: f32,
}

#[derive(Clone, Copy)]
struct St {
    pb: f32,
    pnb: f32,
    lm: f32,
}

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

/// Frames between looks for callsigns to learn (2 s).
const LEARN_EVERY: usize = 250;

pub struct Search {
    alpha: Vec<char>,
    nodes: Vec<Node>,
    child: HashMap<(u32, char), u32>,
    beams: Vec<(u32, St)>,
    pub beam: usize,
    pub words: Option<Words>,
    learned: Vec<String>,
    frames: usize,
    /// The best-class path: its characters with their probability and frame.
    greedy: Vec<(char, f32, usize)>,
    prev: usize,
}

impl Search {
    pub fn new(words: Option<Words>) -> Search {
        Search {
            alpha: ALPHA.chars().collect(),
            nodes: vec![Node { parent: 0, c: ' ', wp: WordPos::default(), wv: 0.0, frame: 0, peak: 0.0 }],
            child: HashMap::new(),
            beams: vec![(0, St { pb: 0.0, pnb: f32::NEG_INFINITY, lm: 0.0 })],
            beam: 16,
            words,
            learned: Vec::new(),
            frames: 0,
            greedy: Vec::new(),
            prev: 0,
        }
    }

    /// Callsigns learned in this line so far.
    pub fn learned(&self) -> &[String] {
        &self.learned
    }

    /// One frame's log-probabilities (blank, then `ALPHA`).
    pub fn push(&mut self, row: &[f32]) {
        debug_assert_eq!(row.len(), CLASSES + 1);
        let t = self.frames;
        self.frames += 1;
        // Best-class path.
        let k = (0..row.len()).max_by(|&a, &b| row[a].total_cmp(&row[b])).unwrap();
        if k != self.prev && k != 0 {
            self.greedy.push((self.alpha[k - 1], row[k].exp(), t));
        }
        self.prev = k;

        let ninf = f32::NEG_INFINITY;
        let cand: Vec<usize> = (1..row.len()).filter(|&k| row[k] > -12.0).collect();
        let mut next: HashMap<u32, St> = HashMap::with_capacity(self.beam * 4);
        let beams = std::mem::take(&mut self.beams);
        for &(id, s) in &beams {
            let tot = lse(s.pb, s.pnb);
            let e = next.entry(id).or_insert(St { pb: ninf, pnb: ninf, lm: s.lm });
            e.pb = lse(e.pb, tot + row[0]);
            let last = if id == 0 { None } else { Some(self.nodes[id as usize].c) };
            for &k in &cand {
                let c = self.alpha[k - 1];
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
                let nid = self.extend(id, c, t);
                let wv = self.nodes[nid as usize].wv;
                let add = if Some(c) == last { s.pb } else { tot } + row[k];
                let n = &mut self.nodes[nid as usize];
                if add > n.peak {
                    n.peak = add;
                    n.frame = t as u32;
                }
                let e = next.entry(nid).or_insert(St { pb: ninf, pnb: ninf, lm: s.lm + wv });
                e.pnb = lse(e.pnb, add);
            }
        }
        let mut v: Vec<(u32, St)> = next.into_iter().collect();
        let sc = |s: &St| lse(s.pb, s.pnb) + s.lm;
        v.sort_by(|a, b| sc(&b.1).total_cmp(&sc(&a.1)));
        v.truncate(self.beam);
        self.beams = v;
        if t > 0 && t % LEARN_EVERY == 0 {
            self.learn();
        }
        if self.nodes.len() > 20_000 {
            self.compact();
        }
    }

    fn extend(&mut self, id: u32, c: char, t: usize) -> u32 {
        if let Some(&n) = self.child.get(&(id, c)) {
            return n;
        }
        let (wp, wv) = match &self.words {
            None => (WordPos::default(), 0.0),
            Some(w) => {
                // The word that ends if this is a gap: is it shaped like a call?
                let callish = c == ' ' && {
                    let mut s = Vec::new();
                    let mut k = id;
                    while k != 0 && self.nodes[k as usize].c != ' ' && s.len() < 12 {
                        s.push(self.nodes[k as usize].c);
                        k = self.nodes[k as usize].parent;
                    }
                    s.reverse();
                    call_like(&s.into_iter().collect::<String>())
                };
                w.step(&self.nodes[id as usize].wp, c, callish)
            }
        };
        self.nodes.push(Node { parent: id, c, wp, wv, frame: t as u32, peak: f32::NEG_INFINITY });
        let n = (self.nodes.len() - 1) as u32;
        self.child.insert((id, c), n);
        n
    }

    /// A callsign read twice in the best text so far is learned for what follows.
    fn learn(&mut self) {
        let Some(w) = &self.words else { return };
        if w.p.learn <= 0.0 {
            return;
        }
        let txt: String = self.path(self.beams[0].0).iter().map(|n| n.0).collect();
        let ws: Vec<&str> = txt.split_whitespace().collect();
        // The last word may still be growing: leave it out.
        let mut counts: HashMap<&str, u32> = HashMap::new();
        for s in &ws[..ws.len().saturating_sub(1)] {
            if call_like(s) {
                *counts.entry(s).or_insert(0) += 1;
            }
        }
        let mut new: Vec<String> = counts.into_iter().filter(|&(s, c)| c >= 2 && !self.learned.iter().any(|x| x == s)).map(|(s, _)| s.to_string()).collect();
        new.sort();
        if let Some(w) = &mut self.words {
            for s in new {
                w.learn(&s);
                self.learned.push(s);
            }
        }
    }

    /// Drops the nodes no beam leads back to.
    fn compact(&mut self) {
        let mut keep = vec![false; self.nodes.len()];
        keep[0] = true;
        for &(id, _) in &self.beams {
            let mut k = id;
            while !keep[k as usize] {
                keep[k as usize] = true;
                k = self.nodes[k as usize].parent;
            }
        }
        let mut map = vec![u32::MAX; self.nodes.len()];
        let mut nodes = Vec::with_capacity(keep.iter().filter(|&&k| k).count());
        for (i, n) in std::mem::take(&mut self.nodes).into_iter().enumerate() {
            if keep[i] {
                map[i] = nodes.len() as u32;
                // Parents come before their children, so theirs is mapped already.
                nodes.push(Node { parent: if i == 0 { 0 } else { map[n.parent as usize] }, ..n });
            }
        }
        self.nodes = nodes;
        self.child = std::mem::take(&mut self.child)
            .into_iter()
            .filter_map(|((p, c), n)| {
                let (p, n) = (*map.get(p as usize)?, *map.get(n as usize)?);
                (p != u32::MAX && n != u32::MAX).then_some(((p, c), n))
            })
            .collect();
        for b in &mut self.beams {
            b.0 = map[b.0 as usize];
        }
    }

    fn path(&self, mut id: u32) -> Vec<(char, usize)> {
        let mut s = Vec::new();
        while id != 0 {
            let n = &self.nodes[id as usize];
            s.push((n.c, n.frame as usize));
            id = n.parent;
        }
        s.reverse();
        s
    }

    /// The best reading so far: the last `max` characters (single spaces, none leading),
    /// each with the network's own probability where its best-class path has the same
    /// character at about the same time (0 where the dictionary or the search supplied it).
    pub fn text(&self, max: usize) -> Vec<NetChar> {
        let mut p = self.path(self.beams[0].0);
        p.dedup_by(|b, a| a.0 == ' ' && b.0 == ' ');
        let p = &p[p.len().saturating_sub(max)..];
        p.iter()
            .map(|&(c, frame)| {
                // The beam's character is emitted at the frame its first spike was taken;
                // the best-class path's at its first frame too: within a few frames.
                let from = self.greedy.partition_point(|x| x.2 + NEAR < frame);
                let q = self.greedy[from..].iter().take_while(|x| x.2 <= frame + NEAR).filter(|x| x.0 == c).map(|x| x.1).fold(0.0, f32::max);
                NetChar { c, q, tx: false, frame }
            })
            .collect()
    }
}

/// Frames (8 ms) within which the beam's character and the best-class path's are the same one.
const NEAR: usize = 6;

/// Edit-distance alignment of `a` and `b`: pairs of indices, `None` for a gap.
pub fn align<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(Option<usize>, Option<usize>)> {
    let (n, m) = (a.len(), b.len());
    let w = m + 1;
    let mut d = vec![0u32; (n + 1) * w];
    for i in 0..=n {
        d[i * w] = i as u32;
    }
    for j in 0..=m {
        d[j] = j as u32;
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[(i - 1) * w + j - 1] + (a[i - 1] != b[j - 1]) as u32;
            d[i * w + j] = sub.min(d[(i - 1) * w + j] + 1).min(d[i * w + j - 1] + 1);
        }
    }
    let (mut i, mut j) = (n, m);
    let mut path = Vec::with_capacity(n.max(m));
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && d[i * w + j] == d[(i - 1) * w + j - 1] + (a[i - 1] != b[j - 1]) as u32 {
            path.push((Some(i - 1), Some(j - 1)));
            i -= 1;
            j -= 1;
        } else if i > 0 && d[i * w + j] == d[(i - 1) * w + j] + 1 {
            path.push((Some(i - 1), None));
            i -= 1;
        } else {
            path.push((None, Some(j - 1)));
            j -= 1;
        }
    }
    path.reverse();
    path
}

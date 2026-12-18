//! Joining the two decoders' readings letter by letter: where they agree, that letter;
//! where they differ, the network's letter if the network was sure of it, else the
//! classic decoder's. Measured on 93 real signals: classic + dictionary 0.177, network +
//! dictionary 0.170, this vote 0.156 (characters wrong per character sent).

use crate::ctc::NetChar;
use crate::present::Shown;

/// The network's own probability at or above which its letter wins.
pub const NET_SURE: f32 = 0.7;

/// Confidence shown for a network letter of probability `p` (the classic scale: 3 and up
/// is a clear letter).
pub fn q_of(p: f32) -> f32 {
    5.0 * p
}

fn is_space(c: char) -> bool {
    c == ' '
}

/// `classic`: the classic decoder's latest text; `net`: the network's (it runs a couple
/// of seconds behind, so the classic text's last characters pass through as they are).
/// Letters the two decoders disagree on, where the classic one is kept, are marked as
/// guesses (shown apart).
pub fn vote(classic: &[(char, Shown)], net: &[NetChar], sure: f32) -> Vec<(char, Shown)> {
    let a: Vec<char> = classic.iter().map(|c| c.0).collect();
    let b: Vec<char> = net.iter().map(|c| c.c).collect();
    let (n, m) = (a.len(), b.len());
    let w = m + 1;
    // Best overlap: +1 a letter in common, -1 a letter that differs or is missing. The
    // network's text reaches further back (it is a window onto the line, and behind), so
    // its start is free; the classic text runs on past the network's end, so its end is.
    let sc = |x: usize, y: usize| if a[x] == b[y] { 1 } else { -1 };
    let mut d = vec![0i32; (n + 1) * w];
    for i in 1..=n {
        d[i * w] = -(i as i32);
        for j in 1..=m {
            d[i * w + j] = (d[(i - 1) * w + j - 1] + sc(i - 1, j - 1)).max(d[(i - 1) * w + j] - 1).max(d[i * w + j - 1] - 1);
        }
    }
    let mut best = (i32::MIN, 0usize, 0usize);
    for i in 0..=n {
        if d[i * w + m] > best.0 {
            best = (d[i * w + m], i, m);
        }
    }
    // Or the network's text runs on past the classic's (each such letter costs one).
    for j in 0..m {
        let c = d[n * w + j] - (m - j) as i32;
        if c > best.0 {
            best = (c, n, j);
        }
    }
    let (_, ei, ej) = best;
    let mut path: Vec<(Option<usize>, Option<usize>)> = (ej..m).rev().map(|j| (None, Some(j))).collect();
    let (mut i, mut j) = (ei, ej);
    while i > 0 && j > 0 {
        let here = d[i * w + j];
        if here == d[(i - 1) * w + j - 1] + sc(i - 1, j - 1) {
            path.push((Some(i - 1), Some(j - 1)));
            i -= 1;
            j -= 1;
        } else if here == d[(i - 1) * w + j] - 1 {
            path.push((Some(i - 1), None));
            i -= 1;
        } else {
            path.push((None, Some(j - 1)));
            j -= 1;
        }
    }
    path.reverse();
    // Before the texts meet (the classic window reaching further back), the classic's.
    let mut out: Vec<(char, Shown)> = classic[..i].to_vec();
    let mut last_q = 1.0;
    for (ia, ib) in path {
        if let Some(j) = ib {
            last_q = net[j].q;
        }
        match (ia, ib) {
            (Some(i), Some(j)) if a[i] == b[j] => out.push(classic[i]),
            (ia, Some(j)) => {
                let x = &net[j];
                if x.q >= sure {
                    let tx = ia.map_or(x.tx, |i| classic[i].1.tx || x.tx);
                    out.push((x.c, Shown { q: q_of(x.q), tx, alt: None, guess: false }));
                } else if let Some(i) = ia {
                    let (c, s) = classic[i];
                    out.push((c, Shown { guess: s.guess || !is_space(c), ..s }));
                }
            }
            (Some(i), None) => {
                // A letter only the classic decoder read. Dropping it where the network was
                // sure around here scored a little better, but takes away letters the user
                // already saw read right (CLOUDY becoming CLUDY, CLOUDY HW running into
                // CLDYHW): it stays, shown as a guess when the network heard nothing there.
                let (c, s) = classic[i];
                if crate::knob("FUSE_DROP", 0.0) > 0.0 && last_q >= sure {
                    continue;
                }
                out.push((c, Shown { guess: s.guess || (!is_space(c) && last_q >= sure), ..s }));
            }
            (None, None) => {}
        }
    }
    out.extend_from_slice(&classic[ei..]);
    // One space between words, none leading.
    let mut clean: Vec<(char, Shown)> = Vec::with_capacity(out.len());
    for x in out {
        if is_space(x.0) && clean.last().is_none_or(|l| is_space(l.0)) {
            continue;
        }
        clean.push(x);
    }
    clean
}

/// The network's reading alone, letters below `dim` probability marked as guesses.
pub fn net_only(net: &[NetChar], dim: f32) -> Vec<(char, Shown)> {
    net.iter().map(|x| (x.c, Shown { q: q_of(x.q), tx: x.tx, alt: None, guess: !is_space(x.c) && x.q < dim })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classic(s: &str) -> Vec<(char, Shown)> {
        s.chars().map(|c| (c, Shown { q: 4.0, ..Default::default() })).collect()
    }

    fn net(s: &str, q: &[f32]) -> Vec<NetChar> {
        s.chars().zip(q).enumerate().map(|(k, (c, &q))| NetChar { c, q, tx: false, frame: k }).collect()
    }

    fn text(v: &[(char, Shown)]) -> String {
        v.iter().map(|c| c.0).collect()
    }

    #[test]
    fn letters_the_net_missed_stay() {
        // The net is sure of "cldyhw" (it lost two letters and the word gap): what the
        // classic decoder read stays, the letters only it read marked as guesses.
        let c = classic("wx cloudy hw");
        let n = net("wx cldyhw", &[0.9; 9]);
        let v = vote(&c, &n, NET_SURE);
        assert_eq!(text(&v), "wx cloudy hw");
        let g: String = v.iter().map(|x| if x.1.guess { '^' } else { '.' }).collect();
        assert_eq!(g, ".....^^.....");
    }

    #[test]
    fn sure_net_letters_win() {
        // The net is sure of the `x`, not of the `q`.
        let c = classic("cq de dl1abc k");
        let n = net("cq de dl1axc", &[0.9, 0.3, 0.9, 0.9, 0.9, 0.9, 0.9, 0.9, 0.9, 0.9, 0.95, 0.9]);
        let v = vote(&c, &n, NET_SURE);
        assert_eq!(text(&v), "cq de dl1axc k");
        // The classic tail (the net hasn't got there yet) is passed as it is.
        assert!(!v.last().unwrap().1.guess);
        // Unsure: the classic letter, marked as a guess.
        let n = net("cq de dl1axc", &[0.9; 12].iter().enumerate().map(|(i, &q)| if i == 10 { 0.4 } else { q }).collect::<Vec<_>>());
        let v = vote(&c, &n, NET_SURE);
        assert_eq!(text(&v), "cq de dl1abc k");
        assert!(v[10].1.guess && !v[9].1.guess);
    }
}

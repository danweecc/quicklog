//! Display touches for decoded text.

/// Words after which a lone "e e" is the "dit dit" sign-off, not two letters.
const SIGN_OFF: &[&str] = &["tu", "73", "72", "88", "tnx", "gl", "gb", "cul", ">", "sk", "k", "bk", "ee"];

/// The sign-off dits are drawn as this.
pub const DIT: char = '\u{b7}';

/// Shows a "dit dit" sign-off (two lone E's after TU, 73, SK and so on) as `· ·`.
pub fn sign_off_dits<T>(line: &mut [(char, T)]) {
    // Word spans [start, end) over non-space characters.
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < line.len() {
        if line[i].0 == ' ' {
            i += 1;
            continue;
        }
        let s = i;
        while i < line.len() && line[i].0 != ' ' {
            i += 1;
        }
        words.push((s, i));
    }
    let word = |line: &[(char, T)], (s, e): (usize, usize)| -> String { line[s..e].iter().map(|(c, _)| c.to_ascii_lowercase()).collect() };
    for w in 1..words.len().saturating_sub(1) {
        let (a, b) = (words[w], words[w + 1]);
        if word(line, a) == "e" && word(line, b) == "e" && SIGN_OFF.contains(&word(line, words[w - 1]).as_str()) {
            line[a.0].0 = DIT;
            line[b.0].0 = DIT;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &str) -> String {
        let mut v: Vec<(char, f32)> = s.chars().map(|c| (c, 5.0)).collect();
        sign_off_dits(&mut v);
        v.iter().map(|(c, _)| *c).collect()
    }

    #[test]
    fn lost_elements_only_where_they_make_a_word() {
        // `q` guessed from `m` + lost dit + `t`; `c` + `q`-from-`mt`; a `w` guessed in a call.
        let s = |alt: Option<crate::soft::Alt>| Shown { q: 5.0, alt, ..Default::default() };
        let line: Vec<(char, Shown)> = vec![
            ('q', s(Some([Some('m'), None, Some('t')]))), ('s', s(None)), ('o', s(None)), (' ', s(None)),
            ('c', s(None)), ('q', s(Some([Some('m'), None, Some('t')]))), (' ', s(None)),
            ('g', s(None)), ('q', s(Some([Some('m'), None, Some('t')]))), (' ', s(None)),
            ('q', s(Some([Some('m'), None, Some('t')]))),
        ];
        let out = lost_elements(&line, &|_| false);
        let text: String = out.iter().map(|c| c.0).collect();
        assert_eq!(text, "qso cq gmt mt");
        let guessed: String = out.iter().map(|c| if c.1.guess { '^' } else { '.' }).collect();
        assert_eq!(guessed, "^....^.......");
        assert!(out.iter().all(|c| c.1.alt.is_none()));
        // A word gap held the guess (`gt nt` as `gt` + `r`-from-lost-dit + `t`): rejected,
        // the space comes back.
        let line: Vec<(char, Shown)> = vec![('g', s(None)), ('t', s(None)), ('r', s(Some([Some(' '), Some('n'), None]))), ('t', s(None))];
        assert_eq!(lost_elements(&line, &|_| false).iter().map(|c| c.0).collect::<String>(), "gt nt");
    }

    #[test]
    fn dit_dit_after_sign_off() {
        assert_eq!(run("73 tu e e"), "73 tu · ·");
        assert_eq!(run("tu  e   e cq"), "tu  ·   · cq");
        assert_eq!(run("> e e"), "> · ·");
        assert_eq!(run("tu e"), "tu e"); // second dit not here yet
        assert_eq!(run("de e e"), "de e e");
        assert_eq!(run("tu e ee"), "tu e ee");
    }
}

/// Hides what noise looks like: a burst (the text between two pauses) with no confident
/// character, or one that is only a lone E, T or I; and, inside a burst, characters whose
/// marks carried almost no evidence. Spaces come out single; a pause becomes one space.
///
/// A signal also stands out from the frequencies beside it (`contrast`); noise, static and
/// wide signals don't. A burst is shown from its first to its last letter that does, and a
/// weaker letter between those (a fade) is kept as long as it stands out a little.
///
/// Our own sending and the other station's are separate bursts, even with no pause between.
///
/// `pending` is a character keyed but not yet confirmed (and whether we were transmitting);
/// it is added at the end with confidence 0 (shown grey) when the burst it belongs to is
/// shown.
pub fn squelch(chars: &[crate::soft::Ch], pending: Option<(char, bool)>) -> Vec<(char, Shown)> {
    let q_burst = crate::knob("Q_BURST", 3.0);
    let q_char = crate::knob("Q_CHAR", 0.5);
    let clear = crate::knob("CONTRAST", 6.0);
    let faded = crate::knob("CONTRAST_FADE", 3.0);
    let mut out: Vec<(char, Shown)> = Vec::new();
    let space = |q: f32, tx: bool| (' ', Shown { q, tx, ..Default::default() });
    let mut last_shown = false;
    // When the last letter shown was decoded, s.
    let mut shown_at = f32::NEG_INFINITY;
    let cont_s = crate::knob("CONT_S", 0.0);
    let q_cont = crate::knob("Q_CONT", q_burst);
    let mut i = 0;
    while i < chars.len() {
        // To the next pause, or to a letter on the other side of a transmission.
        let tx = chars[i..].iter().take_while(|c| !c.pause).find(|c| c.ch != ' ').map(|c| c.tx);
        let mut j = i;
        while j < chars.len() && !chars[j].pause && !(chars[j].ch != ' ' && Some(chars[j].tx) != tx) {
            j += 1;
        }
        let stands_out = |c: &&crate::soft::Ch| c.ch != ' ' && c.contrast >= clear;
        let burst = &chars[i..j];
        let first = burst.iter().position(|c| stands_out(&c)).unwrap_or(burst.len());
        let last = burst.iter().rposition(|c| stands_out(&c)).map_or(first, |k| k + 1);
        let burst = &burst[first..last];
        let letters: Vec<&crate::soft::Ch> = burst.iter().filter(|c| c.ch != ' ').collect();
        // Sure with or without fade tracking: a burst between fades is often sure only with.
        let q_fade = crate::knob("Q_FADE", 1.0) > 0.0;
        // Soon after text shown, the same over going on through a fade: a lower bar.
        let q_need = if letters.first().is_some_and(|c| c.at - shown_at < cont_s) { q_cont } else { q_burst };
        let solid = letters.iter().any(|c| c.q >= q_need || q_fade && c.qf >= q_need);
        let lone_short = letters.len() == 1 && matches!(letters[0].ch, 'e' | 't' | 'i');
        let shown = solid && !lone_short;
        if j == chars.len() {
            last_shown = shown;
        }
        if shown {
            if let Some(c) = letters.last() {
                shown_at = c.at;
            }
            for c in burst {
                if c.ch == ' ' {
                    if out.last().is_some_and(|l| l.0 != ' ') {
                        out.push(space(c.q, c.tx));
                    }
                } else if c.q >= q_char && c.contrast >= faded {
                    out.push((c.ch, Shown { q: c.q, tx: c.tx, alt: c.alt, guess: false }));
                }
            }
        }
        if j < chars.len() && out.last().is_some_and(|l| l.0 != ' ') {
            out.push(space(99.0, false));
        }
        // A pause is used up; a letter after a transmission starts the next burst.
        i = if j < chars.len() && chars[j].pause { j + 1 } else { j };
    }
    if let Some((c, tx)) = pending {
        if last_shown {
            out.push((c, Shown { q: 0.0, tx, ..Default::default() }));
        }
    }
    out
}

/// A character as shown: its confidence (mean evidence over its marks), and whether it was
/// keyed while we were transmitting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub q: f32,
    pub tx: bool,
    /// Made by a guessed lost element; what it reads as without (see `lost_elements`).
    pub alt: Option<crate::soft::Alt>,
    /// A guessed lost element that `lost_elements` kept: show it as a guess.
    pub guess: bool,
}

/// Keeps a character made by guessing a lost dit or dah only where that makes more of its
/// word understood (`cmt` → `cq`, `mtso` → `qso`), marking it `guess`; elsewhere it goes
/// back to what was heard (`gt` stays `gt`, not `q`). `known_call` takes upper case.
pub fn lost_elements(line: &[(char, Shown)], known_call: &dyn Fn(&str) -> bool) -> Vec<(char, Shown)> {
    let mut out = Vec::with_capacity(line.len() + 4);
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
        let plain = |c: &(char, Shown)| -> Vec<(char, Shown)> {
            let s = Shown { alt: None, guess: false, ..c.1 };
            match c.1.alt {
                Some(a) => a.iter().flatten().map(|&ch| (ch, s)).collect(),
                None => vec![(c.0, s)],
            }
        };
        if word.iter().any(|c| c.1.alt.is_some()) {
            let guessed: String = word.iter().map(|c| c.0).collect();
            let heard: String = word.iter().flat_map(plain).map(|c| c.0).collect();
            let heard_n: usize = heard.split(' ').map(|w| crate::words::understood(w, known_call)).sum();
            if crate::words::understood(&guessed, known_call) > heard_n {
                out.extend(word.iter().map(|c| (c.0, Shown { alt: None, guess: c.1.alt.is_some(), ..c.1 })));
                continue;
            }
        }
        out.extend(word.iter().flat_map(plain));
    }
    // A space given back next to one already there.
    out.dedup_by(|b, a| a.0 == ' ' && b.0 == ' ');
    out
}

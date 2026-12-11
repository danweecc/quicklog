//! Puts spaces around the usual CW words in run-together text: `cqcqdeg2bkj` is shown as
//! `cq cq de g2bkj`. Callsigns, and words that only happen to contain a CW word
//! (`first`, `modes`), are left whole.

/// Words split off only when everything around them in the run is understood too: they are
/// short enough to turn up inside other words.
const KNOWN: &[&str] = &[
    "cq", "dx", "de", "es", "ur", "tu", "gl", "gb", "ga", "ge", "gm", "gd", "hr", "hw", "om", "op", "fb", "wx", "nr", "bk", "vy",
    "73", "72", "88", "fer", "thx", "tks", "pse", "agn", "ant", "rig", "wpm", "pwr", "rst", "rprt", "cpy", "cul", "abt", "wid",
    "hpe", "sig", "sigs", "name", "call", "test", "here", "good", "info", "solid", "awt", "cfm",
    // Words a QSO may well have that would otherwise come apart (dr op, sn ow).
    "drop", "snow", "spot", "allow", "rock", "glow", "turkey", "transfer", "contestant",
    // Radio makers, short or English-looking.
    "expert", "collins", "drake", "heil", "flex", "anan", "acom", "icom",
    "best", "all", "beam", "btu", "bug", "dr", "frd", "gn", "gud", "hi", "key", "kw", "loop", "nice", "nw", "rpt", "sri", "sked", "yagi",
    "temp", "vert", "watts", "yl", "579", "589", "559", "449", "339",
    "my", "is", "via", "direct", "buro", "lotw", "cu", "copy", "hard", "wait", "send", "repeat",
    // From morsecode.nl's list of CW abbreviations.
    "33", "55", "ads", "b4", "bd", "bth", "cba", "clg", "clix", "cmg", "cpi", "crd", "cs", "cud", "cuz", "dwn",
    "enuf", "eve", "fd", "fm", "fone", "fq", "freq", "fwd", "gg", "gld", "gnd", "gp", "gs", "ham", "hq", "hrd", "hrs",
    "hv", "hvg", "hvy", "ii", "inpt", "klix", "lid", "lis", "lp", "lsn", "lw", "mgr", "mni", "mom", "msg", "mult",
    "nil", "ok", "onli", "opr", "px", "shud", "stn", "sum", "tfc", "thru",
    "til", "trbl", "trx", "tt", "tx", "txt", "unlis", "up", "urs", "wkd", "wkg", "wl", "wrk", "wud", "ww", "xmas", "xyl",
    "yf", "yr", "sa", "el", "sp", "ow", "mi", "sn", "ot", "oc", "ob", "sed", "ans", "ani",
    // Dipole.
    "dp",
    // Not English, still heard on air.
    "bcp", "mci", "bjr", "dsw", "vx",
];

/// Words distinct enough to be split off whatever is next to them.
const STRONG: &[&str] = &[
    "cuagn", "599", "5nn", "tnx", "qth", "qsl", "qso", "qrz", "qrl", "qrm", "qrn", "qrp", "qro", "qrq", "qrs", "qrt", "qru", "qrv",
    "qrx", "qsb", "qsk", "qsp", "qst", "qsy", "condx", "dipole", "elbug", "eqsl",
    "bcnu", "congrats", "rcvd", "rcvr", "xcvr", "xmtr", "xtal", "watsa", "ufb", "swl", "awdh",
    // Radio makers.
    "yaesu", "kenwood", "knwd", "elecraft", "flexradio", "sunsdr", "hallicrafters", "tentec", "butternut", "hygain",
    "cushcraft", "steppir", "optibeam", "begali", "vibroplex", "alinco",
];

/// A name or place may follow these (`name masa`, `op john`, `qth hr tokyo`, `qsl via
/// ja1abc`): the text after one is split off even if it isn't a known word. Each is a lead
/// only after the words listed with it ("" = at the start of the run).
const LEADS: &[(&str, &[&str])] = &[
    ("name", &["", "my", "ur", "es"]),
    ("op", &["", "my", "ur", "es"]),
    ("is", &["name", "qth", "op"]),
    ("hr", &["name", "qth", "op"]),
    ("via", &["qsl"]),
    ("copy", &["", "solid", "gud", "good", "fb", "hard", "nice", "ok", "ur"]),
    ("pse", &[""]),
];

/// Rig models: letters, then figures, then maybe one of these (`ic7300`, `ft991a`,
/// `ts590sg`, `ftdx101mp`); or just the figures after a maker (`icom 7300`).
const MODEL_ENDS: &[&str] = &["", "a", "d", "s", "sg", "mp", "dn", "h", "e", "pro", "mk2"];
const SHORT_MODELS: &[&str] = &["k2", "k3", "k4", "kx2", "kx3", "k3s", "k4d"];

fn is_model(w: &[char], after_maker: bool) -> bool {
    let text: String = w.iter().collect();
    if SHORT_MODELS.contains(&text.as_str()) {
        return true;
    }
    let letters = w.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let digits = w[letters..].iter().take_while(|c| c.is_ascii_digit()).count();
    let rest: String = w[letters + digits..].iter().collect();
    // Not `dm50`, `hf15`: special-event calls look like that.
    let shape = if after_maker && letters == 0 { (2..=5).contains(&digits) } else { (2..=4).contains(&letters) && (digits >= 3 || letters == 4 && digits >= 2) && digits <= 5 };
    shape && MODEL_ENDS.contains(&rest.as_str()) && !is_call(w)
}

/// A power: `50w`, `100w`, `1kw`.
fn is_power(w: &[char]) -> bool {
    let digits = w.iter().take_while(|c| c.is_ascii_digit()).count();
    let rest: String = w[digits..].iter().collect();
    (1..=4).contains(&digits) && w[0] != '0' && (rest == "w" || rest == "kw")
}

/// Starts of rig models sent apart from their figures (`ic 7300`, `ft 991`).
const MODEL_HEADS: &[&str] = &["ic", "ft", "ts", "ftdx", "icom", "yaesu", "kenwood", "knwd", "rig", "flex", "sunsdr"];

const MAKERS: &[&str] = &["icom", "yaesu", "kenwood", "knwd", "elecraft", "flex", "flexradio", "sunsdr", "expert", "anan", "alinco", "tentec", "collins", "drake", "acom"];

/// Ends of an over that run into the call before them (`ja1abck`).
const ENDS: &[&str] = &["k", "kn", "ar", "bk", "r", "tu"];

/// Words that are surely CW: unknown (garbled) text next to one of these is split off.
/// Not ES, DE, OM, ANT, CALL, FER, SIG...: those turn up inside English words.
const ANCHORS: &[&str] = &[
    "pse", "agn", "hpe", "cpy", "abt", "rprt", "wpm", "pwr", "tks", "thx", "gud", "frd", "sked", "cfm", "awt", "hvy", "rst",
    "rpt", "stn", "msg", "txt", "wkd", "wrk", "watts", "info", "name", "test", "hw", "fb", "sri", "73", "88", "579", "589",
    "559", "449", "339", "33", "55", "solid", "copy", "good", "nice", "best", "beam", "loop", "bug", "key", "bk", "gb", "wx",
    "vy",
];

/// IS only after these (`name is`, `wx is`), not inside words (`risk`, `testis`).
/// Sure words that aren't English: one is enough to split it out of garble. Not RST,
/// STN, SKED: they are inside too many English words (`first`, `understand`, `asked`).
const DISTINCT: &[&str] = &[
    "pse", "agn", "hpe", "cpy", "rprt", "wpm", "pwr", "tks", "thx", "frd", "cfm", "hvy", "rpt", "msg", "txt", "wkd", "wrk", "73",
    "88", "579", "589", "559", "449", "339",
];

/// English around a DISTINCT word: there it isn't split out on its own.
const ENGLISH_STEMS: &[&str] = &[
    "magn", "diagnos", "stagn", "agnos", "agnat", "lapse", "clipse", "llipse", "limpse", "corpse", "copse", "napse", "sorpt", "cerpt", "pwri",
    "pwre", "rptil", "rpte", "champagn", "seed", "pseud", "dragn", "lypse",
];

const IS_AFTER: &[&str] = &["name", "qth", "op", "rig", "ant", "pwr", "wx", "temp", "condx", "sig", "call"];

/// Words a QSO may have that start like OP, NAME or COPY and a name (`opinion`, `option`):
/// such a run is left whole if it is one of these, or ends like one with -s, -ed, -ing...
/// Only words that turn up in QSOs: the rest may come apart (`copycat` → `copy cat`).
static LEAD_WORDS: &str = include_str!("lead_words.txt");

fn english_lead_word(w: &str) -> bool {
    let found = |w: &str| LEAD_WORDS.lines().any(|l| l == w);
    found(w) || ["s", "es", "d", "ed", "ing", "er", "ers", "ly", "ion", "ions"].iter().any(|e| w.strip_suffix(e).is_some_and(|b| b.len() >= 4 && (found(b) || found(&format!("{b}e")))))
}

/// Report run-ons that look like callsigns.
const REPORTS: &[&str] = &["ur5nn", "tu5nn"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Start,
    Known,
    Strong,
    /// A lone R ("roger") at the start of a run or between known words, or a K after one.
    Roger,
    Call,
    /// Unknown text not yet next to a word that is surely CW (tolerant parse only).
    Pending,
    /// A rig model (`ic7300`).
    Model,
    /// A name or place after a lead word (`name masa`).
    Free,
    /// K, KN, AR, BK... after a call.
    End,
    /// The end of a word still being received.
    Tail,
    /// A serial number after a report.
    Number,
    Unknown,
}

/// A callsign: one or two characters (not both digits), a digit, then one to four letters,
/// with an optional `/P` style ending or prefix.
pub(crate) fn is_call(w: &[char]) -> bool {
    if let Some(k) = w.iter().position(|&c| c == '/') {
        let (a, b) = (&w[..k], &w[k + 1..]);
        return (is_call(a) && !b.is_empty() && b.len() <= 4) || (is_call(b) && !a.is_empty() && a.len() <= 4);
    }
    let digit = |i: usize| w.get(i).is_some_and(|c| c.is_ascii_digit());
    (1..=2).any(|p| {
        // A two-character prefix may be letter+digit (S5, E2) or digit+letter (9V).
        let prefix = p < w.len() && w[..p].iter().any(|c| c.is_ascii_alphabetic()) && w[..p].iter().all(|c| c.is_ascii_alphanumeric());
        prefix && digit(p) && (1..=4).contains(&(w.len() - p - 1)) && w[p + 1..].iter().all(|c| c.is_ascii_alphabetic())
    })
}

/// A callsign shape that is likely a call run into what follows: it starts with a known
/// call (ours, the one being worked, one in MASTER.SCP) but isn't one itself, or it ends
/// in K, KN, BK, R... after a call with a suffix of two letters or more (`ja1abck`).
fn doubtful_call(w: &[char], known_call: &dyn Fn(&str) -> bool) -> bool {
    let text: String = w.iter().collect();
    if known_call(&text) {
        return false;
    }
    // `nx5nnqz` is garble around 5NN, not a call.
    text.contains("5nn")
        || (3..w.len()).any(|k| is_call(&w[..k]) && known_call(&w[..k].iter().collect::<String>()))
        || ENDS.iter().any(|e| {
            text.strip_suffix(e).is_some_and(|q| {
                let q: Vec<char> = q.chars().collect();
                is_call(&q) && !q.contains(&'/') && q.iter().rev().take_while(|c| c.is_ascii_alphabetic()).count() >= 2
            })
        })
}

/// The pieces of one word: where each starts and what it is. `open`: the word is still
/// being received, so its end may be the start of a word not yet complete.
fn pieces(w: &[char], known_call: &dyn Fn(&str) -> bool, open: bool) -> Vec<(usize, Kind)> {
    let out = parse(w, known_call, open, false);
    if !out.iter().any(|p| p.1 == Kind::Unknown) || w.len() < 5 || known_call(&w.iter().collect::<String>()) {
        return out;
    }
    // Not all understood: noise and fading garble letters, so allow unknown stretches
    // anywhere (`bgepsek` → `bge pse k`, `tnxxqrfercall` → `tnx xqr fer call`), each next to
    // a word that is surely CW (TNX, PSE, a call...). Keep it only if most of it is then
    // understood (`collapse` isn't `colla pse`, `geomagnetic` isn't `geom agn etic`).
    let t = parse(w, known_call, open, true);
    let ends: Vec<usize> = t.iter().skip(1).map(|p| p.0).chain([w.len()]).collect();
    let (mut known, mut unknown, mut sure, mut distinct) = (0, 0, 0, false);
    for (p, end) in t.iter().zip(ends) {
        if matches!(p.1, Kind::Unknown | Kind::Pending | Kind::Tail) {
            unknown += end - p.0;
        } else {
            known += end - p.0;
            // `pse`, `tnx`, a call, or the K at the end; not `de`, `om` (`detestable`).
            let text: String = w[p.0..end].iter().collect();
            if matches!(p.1, Kind::Call) || (text.len() >= 3 && STRONG.contains(&text.as_str())) || DISTINCT.contains(&text.as_str()) {
                distinct = true;
            }
            if end - p.0 >= 3 || matches!(p.1, Kind::Call | Kind::Model | Kind::Number) || (end == w.len() && matches!(p.1, Kind::Roger | Kind::End)) {
                sure += 1;
            }
        }
    }
    // English trails off in suffixes (`geomagn|etic`, `detest|able`): a finished word
    // doesn't end in unknown text. More understood than not, in at least two sure words.
    let tail = !open && t.last().is_some_and(|p| matches!(p.1, Kind::Unknown | Kind::Pending));
    // With noise and fading most of a line may be garble: a QSO word or call that is
    // no English is split out of it on its own (`xkpsetnvq` → `xk pse tnvq`).
    let english = ENGLISH_STEMS.iter().any(|s| w.iter().collect::<String>().contains(s));
    if (distinct && !english) || (!tail && sure >= 2 && known > unknown) {
        t
    } else {
        out
    }
}

/// The cheapest pieces. `tolerant`: unknown stretches may be anywhere, as long as each
/// sits next to an `ANCHORS` word, a QSO word or a call.
fn parse(w: &[char], known_call: &dyn Fn(&str) -> bool, open: bool, tolerant: bool) -> Vec<(usize, Kind)> {
    let n = w.len();
    let whole: String = w.iter().collect();
    // While a word comes in, `ur5n` is the start of `ur5nn` and `nx5n` likely of 5NN, not a call.
    let report_start = |piece: &[char]| open && (piece.ends_with(&['5', 'n']) || REPORTS.iter().any(|r| r.len() > piece.len() && r.chars().zip(piece).all(|(a, b)| a == *b)));
    let call = |piece: &[char]| is_call(piece) && !doubtful_call(piece, known_call) && !report_start(piece);
    // Next to garble, a call needs two letters after its figure (`temp20c` isn't `tem p20c`).
    let sure_call = |piece: &[char]| call(piece) && piece.iter().rev().take_while(|c| c.is_ascii_alphabetic()).count() >= 2;
    let one = vec![(0, Kind::Unknown)];
    if KNOWN.contains(&whole.as_str()) {
        return vec![(0, Kind::Known)];
    }
    if STRONG.contains(&whole.as_str()) {
        return vec![(0, Kind::Strong)];
    }
    if call(w) && !REPORTS.contains(&whole.as_str()) {
        return vec![(0, Kind::Call)];
    }
    // The K that ends an over: `hwk`, `fbk`.
    if n == 3 && w[2] == 'k' && (KNOWN.contains(&&whole[..2]) || STRONG.contains(&&whole[..2])) {
        return vec![(0, Kind::Known), (2, Kind::Roger)];
    }
    if n < 4 || english_lead_word(&whole) {
        return one;
    }
    // Cheapest way to cover the word with pieces: best[i] lists, for each kind of piece
    // ending at i, its cost and the start and kind of that piece's predecessor.
    const KINDS: [Kind; 12] = [Kind::Start, Kind::Known, Kind::Strong, Kind::Roger, Kind::Call, Kind::Model, Kind::Free, Kind::End, Kind::Tail, Kind::Number, Kind::Unknown, Kind::Pending];
    let mut best = vec![[None::<(u32, usize, usize)>; KINDS.len()]; n + 1];
    best[0][0] = Some((0, 0, 0));
    for i in 0..n {
        for p in 0..KINDS.len() {
            let Some((cost, ps, pp)) = best[i][p] else { continue };
            let prev = KINDS[p];
            let prev_word: String = w[ps..i].iter().collect();
            let after_maker = matches!(prev, Kind::Known | Kind::Strong) && MAKERS.contains(&prev_word.as_str());
            // After a lead word, a name of three letters or more (two after COPY).
            let free_min = if prev_word == "copy" || prev_word == "pse" { 2 } else { 3 };
            let lead = matches!(prev, Kind::Known | Kind::Strong) && {
                let word = prev_word.clone();
                let before: String = match KINDS[pp] {
                    Kind::Start => String::new(),
                    _ => w[best[ps][pp].map_or(0, |b| b.1)..ps].iter().collect(),
                };
                LEADS.iter().any(|(l, after)| *l == word && after.contains(&before.as_str()))
            };
            let anchor_before = matches!(prev, Kind::Strong | Kind::Model | Kind::Number)
                || (prev == Kind::Call && prev_word.chars().rev().take_while(|c| c.is_ascii_alphabetic()).count() >= 2)
                || prev == Kind::Known && ANCHORS.contains(&prev_word.as_str());
            for j in i + 1..=n {
                let piece = &w[i..j];
                let text: String = piece.iter().collect();
                if tolerant {
                    let mut put = |kind: Kind, c: u32| {
                        let k = KINDS.iter().position(|x| *x == kind).unwrap();
                        if best[j][k].is_none_or(|b| cost + c < b.0) {
                            best[j][k] = Some((cost + c, i, p));
                        }
                    };
                    // Next to unknown text only words of three letters or more, or a call:
                    // `hw`, `gb`, `fb` are too easily part of garble or English (`patchwork`).
                    let anchor = (text.len() >= 3 && (STRONG.contains(&text.as_str()) || ANCHORS.contains(&text.as_str()))) || sure_call(piece) || is_model(piece, false);
                    if prev == Kind::Pending {
                        // Unknown text before must be followed by a sure word.
                        if anchor {
                            let kind = if STRONG.contains(&text.as_str()) { Kind::Strong } else if sure_call(piece) { Kind::Call } else if ANCHORS.contains(&text.as_str()) { Kind::Known } else { Kind::Model };
                            put(kind, if kind == Kind::Call && !known_call(&text) { 3 } else { 1 });
                        }
                        continue;
                    }
                    // A short word that isn't surely CW (`ob`, `ge`, `gl`) doesn't stand next to
                    // unknown text: that is likely more of the garble.
                    let weak_before = !matches!(prev, Kind::Start | Kind::Call | Kind::Model | Kind::Number) && prev_word.len() <= 2;
                    if !matches!(prev, Kind::Unknown) && !weak_before && piece.len() >= 2 && piece.iter().all(|c| c.is_ascii_alphanumeric()) {
                        put(if anchor_before { Kind::Unknown } else { Kind::Pending }, 6 + 4 * (j - i) as u32);
                    }
                    if prev == Kind::Unknown {
                        // After unknown text that follows a sure word, any word.
                        if text.len() >= 3 && STRONG.contains(&text.as_str()) {
                            put(Kind::Strong, 1);
                        } else if text.len() >= 3 && KNOWN.contains(&text.as_str()) {
                            put(Kind::Known, 1);
                        } else if sure_call(piece) {
                            put(Kind::Call, 3);
                        } else if is_model(piece, false) {
                            put(Kind::Model, 3);
                        }
                        continue;
                    }
                }
                let mut put = |kind: Kind, c: u32| {
                    let k = KINDS.iter().position(|x| *x == kind).unwrap();
                    if best[j][k].is_none_or(|b| cost + c < b.0) {
                        best[j][k] = Some((cost + c, i, p));
                    }
                };
                let after_digit = i > 0 && w[i - 1].is_ascii_digit();
                if STRONG.contains(&text.as_str()) && !(after_digit && prev == Kind::Unknown) {
                    put(Kind::Strong, 1);
                }
                if matches!(prev, Kind::Unknown | Kind::Tail) {
                    continue; // only a distinct word may follow something not understood
                }
                // IS after RIG, PWR...; or opening a run before a figure (`is50w`).
                let is_ok = IS_AFTER.iter().any(|a| w[ps..i].iter().copied().eq(a.chars())) || (i == 0 && w.get(j).is_some_and(|c| c.is_ascii_digit()));
                // Icom's IC sent on its own, only twice over or before figures (`icic`,
                // `ic7300` is a model anyway): elsewhere it is part of words (`anthropic`).
                let ic = text == "ic" && (w[j..].starts_with(&['i', 'c']) || i >= 2 && w[i - 2..i] == ['i', 'c']);
                if ic || KNOWN.contains(&text.as_str()) && (text != "is" || is_ok) {
                    put(Kind::Known, 1);
                }
                if matches!(prev, Kind::Start | Kind::Known | Kind::Strong) && is_power(piece) {
                    put(Kind::Number, 2);
                }
                if open && j == n && prev != Kind::Start {
                    put(Kind::Tail, 4 + 4 * (j - i) as u32);
                }
                // K after a name ending in a vowel (`masa k`; `mark`, `jack` stay names).
                if prev == Kind::Free && text == "k" && j == n && "aeiouy".contains(w[i - 1]) {
                    put(Kind::Roger, 3);
                }
                if prev == Kind::Free {
                    continue; // after a name, only known words
                }
                if matches!(prev, Kind::Known | Kind::Strong) && text == "kn" && j == n {
                    put(Kind::End, 3);
                }
                // R may also open a run (ragn, rrst), as long as what follows is understood.
                if matches!(prev, Kind::Known | Kind::Strong | Kind::Call) && (text == "r" && j < n || text == "k") || prev == Kind::Start && text == "r" {
                    put(Kind::Roger, 3);
                }
                if prev == Kind::Call && ENDS.contains(&text.as_str()) {
                    put(Kind::End, 3);
                }
                if matches!(prev, Kind::Start | Kind::Known | Kind::Strong | Kind::Roger) && call(piece) {
                    // A call we know (ours, the one worked) is likelier than one shaped
                    // out of its tail: `r9v1zv` is R 9V1ZV, not R9 V1ZV.
                    put(Kind::Call, if known_call(&text) { 1 } else { 3 });
                }
                if prev == Kind::Call && call(piece) {
                    // A call twice (`yb1jcdyb1jcd`), less likely than call, word, call; but
                    // likely for a call we know.
                    put(Kind::Call, if known_call(&text) { 2 } else { 5 });
                }
                if matches!(prev, Kind::Start | Kind::Known | Kind::Strong | Kind::Call | Kind::Model) && is_model(piece, after_maker) {
                    // A four-letter start (`ftdx101`) is rarer than a word and a model (`is ic7300`).
                    put(Kind::Model, if piece.iter().take_while(|c| c.is_ascii_alphabetic()).count() == 4 { 5 } else { 3 });
                }
                if lead && piece.len() >= free_min && piece.iter().all(|c| c.is_ascii_alphabetic()) {
                    // A name starting with IS or HR is more likely those and then the name.
                    let lead_inside = LEADS.iter().any(|(l, _)| text.starts_with(l) && text.len() > l.len());
                    put(Kind::Free, 4 + 4 * (j - i) as u32 + 2 * lead_inside as u32);
                }
                if prev == Kind::Strong && after_digit | (w[i - 1] == 'n') && j == n && piece.iter().all(|c| c.is_ascii_digit()) {
                    put(Kind::Number, 2);
                }
                if matches!(prev, Kind::Start | Kind::Strong) && !tolerant {
                    put(Kind::Unknown, 4 + 4 * (j - i) as u32);
                }
            }
        }
    }
    // Unknown text at the end must already have a sure word before it.
    let Some((mut k, _)) = (0..KINDS.len()).filter(|&k| KINDS[k] != Kind::Pending).filter_map(|k| best[n][k].map(|b| (k, b.0))).min_by_key(|b| b.1) else { return one };
    let mut out = Vec::new();
    let mut j = n;
    while let Some((_, i, p)) = best[j][k] {
        out.push((i, KINDS[k]));
        if i == 0 {
            break;
        }
        (j, k) = (i, p);
    }
    out.reverse();
    out
}

/// Adds spaces between run-together CW words. `known_call` says whether a callsign
/// (upper case) is known to exist (ours, the one being worked, MASTER.SCP): a run that
/// starts with one is split after it.
/// How many letters of `word` are understood: in known words, Q-codes, reports, calls
/// (`known_call` takes upper case). Used to choose between two readings of a word.
pub fn understood(word: &str, known_call: &dyn Fn(&str) -> bool) -> usize {
    let w: Vec<char> = word.chars().map(|c| c.to_ascii_lowercase()).collect();
    if w.is_empty() {
        return 0;
    }
    let known = |c: &str| known_call(&c.to_ascii_uppercase());
    let p = pieces(&w, &known, false);
    let ends: Vec<usize> = p.iter().skip(1).map(|x| x.0).chain([w.len()]).collect();
    p.iter().zip(ends).filter(|(x, _)| !matches!(x.1, Kind::Unknown | Kind::Pending | Kind::Tail | Kind::Free)).map(|(x, e)| e - x.0).sum()
}

/// `understood` for a word already in lower case, with `known` taking lower case.
fn understood_lower(w: &[char], known: &dyn Fn(&str) -> bool) -> usize {
    if w.is_empty() {
        return 0;
    }
    let p = pieces(w, known, false);
    let ends: Vec<usize> = p.iter().skip(1).map(|x| x.0).chain([w.len()]).collect();
    p.iter().zip(ends).filter(|(x, _)| !matches!(x.1, Kind::Unknown | Kind::Pending | Kind::Tail | Kind::Free)).map(|(x, e)| e - x.0).sum()
}

/// The words of a line: where each starts and ends (letters, figures and slashes).
fn word_spans<T>(line: &[(char, T)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let s = i;
        while i < line.len() && (line[i].0.is_ascii_alphanumeric() || line[i].0 == '/') {
            i += 1;
        }
        if i > s {
            out.push((s, i));
        }
        i += 1;
    }
    out
}

/// Two calls one letter apart, as a lost or added element makes them (`bg7ssk`, `sg7ssk`).
fn one_off(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.chars().zip(b.chars()).filter(|(x, y)| x != y).count() <= 1
}

/// Calls ending in K that the line shows keep their K (`bg7ssk`), where it could
/// otherwise be the K that ends an over (`bg7ss k`). The line is read without its spaces
/// (the decoder's word gaps may be anywhere): the call comes at least twice (counting
/// ones a letter off), never without its K, and at least once its K is followed straight
/// away by the call again or by PSE (`bg7ssk bg7ssk pse k`), where no over has ended.
fn calls_with_k<T>(line: &[(char, T)]) -> Vec<String> {
    let w: Vec<char> = line.iter().map(|c| c.0.to_ascii_lowercase()).filter(|c| *c != ' ').collect();
    let alnum = |c: &char| c.is_ascii_alphanumeric();
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut bare: Vec<String> = Vec::new();
    for a in 0..w.len() {
        for b in a + 4..=w.len().min(a + 9) {
            let p = &w[a..b];
            if !p.iter().all(alnum) || !is_call(p) {
                continue;
            }
            if w.get(b) != Some(&'k') {
                bare.push(p.iter().collect());
            }
            if b - a >= 5 && p[p.len() - 1] == 'k' && is_call(&p[..p.len() - 1]) && p.iter().rev().skip(1).take_while(|c| c.is_ascii_alphabetic()).count() >= 2 {
                found.push((b, p.iter().collect()));
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for (_, t) in &found {
        if out.contains(t) || bare.contains(&t[..t.len() - 1].to_string()) {
            continue;
        }
        let family: Vec<&(usize, String)> = found.iter().filter(|(_, u)| one_off(t, u)).collect();
        let again = family.iter().any(|(end, _)| {
            let next: String = w[*end..].iter().take(9).collect();
            next.starts_with("pse") || found.iter().any(|(_, u)| one_off(t, u) && next.starts_with(u.as_str())) || family.iter().any(|(_, u)| next.starts_with(&u[..u.len() - 1]))
        });
        if family.len() >= 2 && again {
            out.push(t.clone());
        }
    }
    out
}

/// Words the decoder parted at a gap too long for a letter space, put back together where
/// together they make clearly more sense; letters never change, only spaces:
/// - two or three pieces wholly understood together but not apart (`p se` → `pse`,
///   `ici c` → `ic ic`); with figures in them, if they then make calls the line or the
///   log knows and clearly more is understood (`bg7sskb g7sskp se` → `bg7ssk bg7ssk pse`;
///   not `ft8 dm50ant`, `ic 73 00`);
/// - figures after a rig's make (`ic 73 00` → `ic 7300`), never a lone 73 elsewhere;
/// - a word sent twice, its first copy run into what was before it, where the sender is
///   doubling his words (`grur ur rig rig` → `gr ur ur rig rig`).
fn join_across<T: Copy>(line: &[(char, T)], open: bool, known: &dyn Fn(&str) -> bool) -> Vec<(char, T)> {
    let mut line = line.to_vec();
    let lower = |l: &[(char, T)]| -> Vec<char> { l.iter().map(|c| c.0.to_ascii_lowercase()).collect() };
    let plain = |w: &[char]| w.iter().all(|c| c.is_ascii_alphanumeric());
    let calls_known = |w: &[char]| {
        let ps = pieces(w, known, false);
        let ends: Vec<usize> = ps.iter().skip(1).map(|p| p.0).chain([w.len()]).collect();
        let mut calls = ps.iter().zip(ends).filter(|(p, _)| p.1 == Kind::Call).peekable();
        calls.peek().is_some() && calls.all(|(p, e)| known(&w[p.0..e].iter().collect::<String>()))
    };
    let mut k = 0;
    'next: loop {
        let spans = word_spans(&line);
        if k + 1 >= spans.len() {
            break;
        }
        // Up to three words in a row, one space apart.
        let mut run = vec![spans[k]];
        for s in &spans[k + 1..] {
            let last = run[run.len() - 1];
            if run.len() == 3 || s.0 != last.1 + 1 || line[last.1].0 != ' ' {
                break;
            }
            run.push(*s);
        }
        let words: Vec<Vec<char>> = run.iter().map(|&(s, e)| lower(&line[s..e])).collect();
        for n in (2..=run.len()).rev() {
            let ws = &words[..n];
            if !ws.iter().all(|w| plain(w)) {
                continue;
            }
            let both: Vec<char> = ws.concat();
            let apart: usize = ws.iter().map(|w| understood_lower(w, known)).sum();
            let letters = both.iter().all(|c| c.is_ascii_alphabetic());
            // Not words each understood (`tu 73`), but two parts of one.
            let parts = ws.iter().filter(|w| understood_lower(w, known) < w.len()).count() >= if n == 2 { 2 } else { 1 };
            let together = understood_lower(&both, known);
            // Letters: wholly understood together. With figures, calls the line or the log
            // knows, with clearly more understood (garble may stay around them).
            let better = if letters { together == both.len() } else { calls_known(&both) && (together == both.len() || together >= apart + 3) };
            if parts && apart < both.len() && better {
                for m in (1..n).rev() {
                    line.remove(run[m].0 - 1);
                }
                continue 'next; // the joined word may join the next too
            }
        }
        let (a, b) = (run[0], *run.get(1).unwrap_or(&run[0]));
        if run.len() < 2 {
            k += 1;
            continue;
        }
        let (wa, wb) = (&words[0], &words[1]);
        // Rig figures: the word before ends in a make or model start.
        let digits = |w: &[char]| w.iter().all(|c| c.is_ascii_digit());
        if digits(wa) && digits(wb) && (3..=5).contains(&(wa.len() + wb.len())) && k > 0 && spans[k - 1].1 + 1 == a.0 {
            let before = lower(&line[spans[k - 1].0..spans[k - 1].1]);
            let ps = pieces(&before, known, false);
            let last: String = before[ps.last().map_or(0, |p| p.0)..].iter().collect();
            if MODEL_HEADS.contains(&last.as_str()) {
                line.remove(a.1);
                continue;
            }
        }
        // A word sent twice: `grur ur`.
        let last_open = open && b.1 == line.len();
        let doubled = |w: &[char]| w.len() >= 2 && {
            let t: String = w.iter().collect();
            KNOWN.contains(&t.as_str()) || STRONG.contains(&t.as_str())
        };
        // Only where the sender is plainly doubling his words: another word sent twice
        // within the next few, maybe run into what follows (`grur ur rig rigokok`; not
        // `four ur`).
        let later: Vec<Vec<char>> = spans[k + 2..].iter().take(4).map(|&(s, e)| lower(&line[s..e])).collect();
        let doubling = later.windows(2).any(|p| p[0].len() >= 2 && p[1].starts_with(&p[0]));
        if !last_open && doubling && plain(wa) && doubled(wb) && wa.len() > wb.len() && wa.ends_with(wb) && understood_lower(wa, known) < wa.len() {
            let at = a.1 - wb.len();
            let st = line[at].1;
            line.insert(at, (' ', st));
        }
        k += 1;
    }
    line
}

pub fn split_words<T: Copy>(line: &[(char, T)], known_call: &dyn Fn(&str) -> bool) -> Vec<(char, T)> {
    Spacer::default().split(line, false, known_call)
}

/// Spacing for a line that is still coming in. The word at the end may be unfinished
/// (`cqcqdxdeja`): what is understood before it is spaced anyway (`cq cq dx de ja`). And
/// a space once shown stays as more letters arrive, unless they make a longer known word
/// or callsign across it (`cu ag` + N → `cuagn`), or the letters before it change.
#[derive(Clone, Default)]
pub struct Spacer {
    /// Words recently shown at the end of the line, with where they were spaced.
    shown: Vec<(String, Vec<usize>)>,
}

impl Spacer {
    /// `line` spaced. `open`: its last word is still being received.
    pub fn split<T: Copy>(&mut self, line: &[(char, T)], open: bool, known_call: &dyn Fn(&str) -> bool) -> Vec<(char, T)> {
        // Calls the line itself shows to end in K (`bg7ssk` sent again and again), and one
        // letter off one of those (`sg7ssk`, a lost dah).
        let with_k = calls_with_k(line);
        let near = |c: &str| {
            with_k.iter().any(|k| k == c || (k.len() == c.len() && c.ends_with('k') && k.chars().zip(c.chars()).filter(|(a, b)| a != b).count() == 1))
        };
        let known = |c: &str| known_call(&c.to_ascii_uppercase()) || near(c);
        let joined = join_across(line, open, &known);
        let line = &joined[..];
        let mut out = Vec::with_capacity(line.len() + 16);
        let mut i = 0;
        while i < line.len() {
            let s = i;
            while i < line.len() && (line[i].0.is_ascii_alphanumeric() || line[i].0 == '/') {
                i += 1;
            }
            let word: Vec<char> = line[s..i].iter().map(|c| c.0.to_ascii_lowercase()).collect();
            let last = open && i == line.len();
            let cuts = self.cuts(&word, &known, last);
            for (k, &c) in line[s..i].iter().enumerate() {
                if cuts.contains(&k) {
                    out.push((' ', c.1));
                }
                out.push(c);
            }
            if i < line.len() {
                // A prosign stands on its own: `fb+9v1zv` → `fb AR 9v1zv`.
                let prosign = crate::morse::prosign(line[i].0).is_some();
                if prosign && out.last().is_some_and(|l: &(char, T)| l.0 != ' ') {
                    out.push((' ', line[i].1));
                }
                out.push(line[i]); // a space, prosign or punctuation mark
                if prosign && line.get(i + 1).is_some_and(|n| n.0 != ' ') {
                    out.push((' ', line[i].1));
                }
                i += 1;
            }
        }
        out
    }

    fn cuts(&mut self, w: &[char], known: &dyn Fn(&str) -> bool, open: bool) -> Vec<usize> {
        if w.is_empty() {
            return Vec::new();
        }
        // A slash run into a word (`/ant`): the word comes off it.
        if w[0] == '/' && w.len() > 2 && !w[1..].contains(&'/') && understood_lower(&w[1..], known) == w.len() - 1 {
            return [1].into_iter().chain(pieces(&w[1..], known, open).iter().skip(1).map(|p| p.0 + 1)).collect();
        }
        let ps = pieces(w, known, open);
        let mut cuts: Vec<usize> = ps.iter().skip(1).map(|p| p.0).collect();
        let text: String = w.iter().collect();
        // Spaces shown before for the start of this word stay, unless a known word or
        // call now spans them.
        if let Some((seen, old)) = self.shown.iter().filter(|(t, _)| text.starts_with(t.as_str())).max_by_key(|(t, _)| t.len()) {
            for &c in old {
                let inside = ps.iter().enumerate().any(|(k, &(a, kind))| {
                    let b = ps.get(k + 1).map_or(w.len(), |p| p.0);
                    a < c && c < b && matches!(kind, Kind::Known | Kind::Strong | Kind::Call)
                });
                if c < seen.len() && !inside && !cuts.contains(&c) {
                    cuts.push(c);
                }
            }
            cuts.sort_unstable();
        }
        if open {
            self.shown.retain(|(t, _)| *t != text);
            self.shown.push((text, cuts.clone()));
            if self.shown.len() > 32 {
                self.shown.remove(0);
            }
        }
        cuts
    }
}

/// The callsigns in a line: start, end and the call in capitals. Very short ones (under
/// four characters) are left out: noise makes those too easily.
pub fn find_calls<T>(line: &[(char, T)]) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let s = i;
        while i < line.len() && (line[i].0.is_ascii_alphanumeric() || line[i].0 == '/') {
            i += 1;
        }
        let word: Vec<char> = line[s..i].iter().map(|c| c.0.to_ascii_lowercase()).collect();
        if word.len() >= 4 && is_call(&word) {
            out.push((s, i, word.iter().collect::<String>().to_ascii_uppercase()));
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &str) -> String {
        let v: Vec<(char, f32)> = s.chars().map(|c| (c, 5.0)).collect();
        split_words(&v, &|c| c == "9V1ZV" || c == "W1AW" || c == "W1AWK").iter().map(|c| c.0).collect()
    }

    #[test]
    fn run_together_words() {
        assert_eq!(run("cqcqcqdehs8qmz"), "cq cq cq de hs8qmz");
        assert_eq!(run("tnxferrurrst5nn599,cuagn glgb73tu>"), "tnx fer r ur rst 5nn 599,cuagn gl gb 73 tu >");
        assert_eq!(run("yh0onndeg2bkj"), "yh0onn de g2bkj");
        assert_eq!(run("cqdx ur5nn tu5nn"), "cq dx ur 5nn tu 5nn");
        assert_eq!(run("5nn001 rst599"), "5nn 001 rst 599");
        assert_eq!(run("xyzqthabc"), "xyz qth abc");
        assert_eq!(run("psekde 5nnk"), "pse k de 5nn k");
        assert_eq!(run("hpecuagn tnxferfbrprtursigbest condxfbhi"), "hpe cuagn tnx fer fb rprt ur sig best condx fb hi");
    }

    #[test]
    fn agn() {
        assert_eq!(run("cuagn"), "cuagn");
        assert_eq!(run("tnxagn"), "tnx agn");
        assert_eq!(run("tnxragn"), "tnx r agn");
        assert_eq!(run("tnxcuagn"), "tnx cuagn");
        assert_eq!(run("ragn rant rrst"), "r agn r ant r rst");
        assert_eq!(run("rr rst rprt rig rx rpt rage"), "rr rst rprt rig rx rpt rage");
        assert_eq!(run("pseagn"), "pse agn");
    }

    #[test]
    fn names_after_name_op_qth() {
        assert_eq!(run("mynamemasa nameisjohn opmasa mynameismasahw"), "my name masa name is john op masa my name is masa hw");
        assert_eq!(run("namemasa qthtokyo qthhrtokyo"), "name masa qth tokyo qth hr tokyo");
        // Words that only start like that stay whole.
        assert_eq!(run("myth island open named opera opal options myopia viable risk resistance anthropic"), "myth island open named opera opal options myopia viable risk resistance anthropic");
    }

    #[test]
    fn callsigns_inside_runs() {
        assert_eq!(run("deja1abc vu2rbideja1abck 9v1zvdeja1abc tu9v1zv"), "de ja1abc vu2rbi de ja1abc k 9v1zv de ja1abc tu 9v1zv");
        assert_eq!(run("cqcqdeyb1jcdyb1jcdk ja1abckn ja1abcbk dehs8qmzr"), "cq cq de yb1jcd yb1jcd k ja1abc kn ja1abc bk de hs8qmz r");
        // Known calls (ours, the one worked, MASTER.SCP) split off what follows them.
        assert_eq!(run("9v1zvde w1awde g0abcde"), "9v1zv de w1aw de g0abc de");
        assert_eq!(run("5nn ja1ak g0abc/p"), "5nn ja1ak g0abc/p");
    }

    #[test]
    fn qsl_via() {
        assert_eq!(run("qslviaburo vialotw qslviaja1abc qslviaeqsl qsldirect"), "qsl via buro via lotw qsl via ja1abc qsl via eqsl qsl direct");
        assert_eq!(run("trivial vial viable aviation deviate"), "trivial vial viable aviation deviate");
    }

    /// The text shown as `text` comes in a letter at a time, and the final line.
    fn letters(text: &str) -> (Vec<String>, String) {
        let known = |c: &str| c == "9V1ZV";
        let v: Vec<(char, f32)> = text.chars().map(|c| (c, 5.0)).collect();
        let mut sp = Spacer::default();
        let shown = |l: Vec<(char, f32)>| l.iter().map(|c| c.0).collect::<String>();
        let steps = (1..=v.len()).map(|n| shown(sp.split(&v[..n], true, &known))).collect();
        (steps, shown(sp.split(&v, false, &known)))
    }

    /// Where the spaces are, as places in the text without them.
    fn spaces(s: &str) -> Vec<usize> {
        let mut n = 0;
        let mut out = Vec::new();
        for c in s.chars() {
            if c == ' ' {
                out.push(n);
            } else {
                n += 1;
            }
        }
        out
    }

    #[test]
    fn steady_while_coming_in() {
        for (text, end) in [
            ("cqcqdxdeja4aqzk", "cq cq dx de ja4aqz k"),
            ("mynamemasa", "my name masa"),
            ("tnxfercallur5nn", "tnx fer call ur 5nn"),
            ("9v1zvdeja1abc", "9v1zv de ja1abc"),
            ("mynamemasak", "my name masa k"),
        ] {
            let (steps, last) = letters(text);
            assert_eq!(last, end);
            assert_eq!(steps.last().unwrap(), end, "{steps:?}");
            // A space once shown stays.
            for w in steps.windows(2) {
                assert!(spaces(&w[0]).iter().all(|s| spaces(&w[1]).contains(s)), "{steps:?}");
            }
        }
        assert_eq!(letters("cqcqdxdeja").0[7..], ["cq cq dx de", "cq cq dx de j", "cq cq dx de ja"]);
        assert_eq!(letters("rst").0, ["r", "rs", "rst"]);
        assert_eq!(letters("5nn").0, ["5", "5n", "5nn"]);
        // A space goes only when the new letter makes a longer known word across it.
        assert_eq!(letters("cuagn").0, ["c", "cu", "cua", "cu ag", "cuagn"]);
        assert_eq!(letters("cuagx").0, ["c", "cu", "cua", "cu ag", "cu agx"]);
        assert_eq!(letters("hpecuagn").0[5..], ["hpe cu a", "hpe cu ag", "hpe cuagn"]);
        assert_eq!(letters("urrst").0, ["u", "ur", "urr", "ur r s", "ur rst"]);
        assert_eq!(letters("ur5nn").0, ["u", "ur", "ur5", "ur 5n", "ur 5nn"]);
    }

    #[test]
    fn a_longer_word_may_join_across_a_space() {
        // CUAG shown as CU AG: the N makes it CUAGN, but anything else keeps the space.
        let v = |t: &str| t.chars().map(|c| (c, 5.0)).collect::<Vec<_>>();
        let shown = |l: Vec<(char, f32)>| l.iter().map(|c| c.0).collect::<String>();
        let no = |_: &str| false;
        let mut sp = Spacer { shown: vec![("cuag".into(), vec![2])] };
        assert_eq!(shown(sp.split(&v("cuagn"), true, &no)), "cuagn");
        let mut sp = Spacer { shown: vec![("cuag".into(), vec![2])] };
        assert_eq!(shown(sp.split(&v("cuagx"), true, &no)), "cu agx");
        // A correction before the space drops it.
        let mut sp = Spacer { shown: vec![("cuag".into(), vec![2])] };
        assert_eq!(shown(sp.split(&v("cxag"), true, &no)), "cxag");
    }

    #[test]
    fn abbreviations() {
        assert_eq!(run("tnxfercallomhpecul bcpmci wxsunnytemp20c"), "tnx fer call om hpe cul bcp mci wxsunnytemp20c");
        assert_eq!(run("hvyqrmhrsorri ufbcongrats xcvrftdx10"), "hvy qrm hrsorri ufb congrats xcvr ftdx10");
        // Words a QSO may have stay whole; words that it won't may come apart.
        assert_eq!(run("allow snow spot rock glow turkey specs satellite sporadic answer"), "allow snow spot rock glow turkey specs satellite sporadic answer");
        assert_eq!(run("pseqrsom snowk sasn"), "pse qrs om snow k sa sn");
    }

    #[test]
    fn copy() {
        assert_eq!(run("solidcopy gudcopy fbcopy hardcopy urcpyfb copyfbk"), "solid copy gud copy fb copy hard copy ur cpy fb copy fb k");
        // At the start of a run COPY comes off whatever follows (COPYRIGHT isn't QSO talk).
        assert_eq!(run("copyxq copyright hardy hardware orchard microscopy"), "copy xq copy right hardy hardware orchard microscopy");
    }

    #[test]
    fn pse() {
        assert_eq!(run("psewait psesend psexyz psek pseqsl psecallagn psergn pserpt"), "pse wait pse send pse xyz pse k pse qsl pse call agn pse r gn pse rpt");
        assert_eq!(run("eclipse collapse glimpse"), "eclipse collapse glimpse");
    }

    #[test]
    fn known_words_after_an_unknown_head() {
        assert_eq!(run("bgepsek xqrtnx fooagnpse qrmpserpt mynamemasapsek"), "bge pse k xqr tnx foo agn pse qrm pse rpt my name masa pse k");
        assert_eq!(run("masahw collapse eclipse contest contests phantom parallel mechanics transfer contestant"), "masahw collapse eclipse contest contests phantom parallel mechanics transfer contestant");
        assert_eq!(letters("bgepsek").0, ["b", "bg", "bge", "bgep", "bgeps", "bge pse", "bge pse k"]);
    }

    #[test]
    fn roger_before_our_call() {
        assert_eq!(run("r9v1zvdejf3bfs rr9v1zvdejf3bfs"), "r 9v1zv de jf3bfs rr 9v1zv de jf3bfs");
    }

    #[test]
    fn prosigns_stand_apart() {
        assert_eq!(run("tnxfb+9v1zvdeja1abc("), "tnx fb + 9v1zv de ja1abc (");
        assert_eq!(run("73 tu> e e"), "73 tu > e e");
        assert_eq!(run("+ cq = de ~"), "+ cq = de ~");
        assert_eq!(letters("fb+9v1zv").0, ["f", "fb", "fb +", "fb + 9", "fb + 9v", "fb + 9v1", "fb + 9v1z", "fb + 9v1zv"]);
    }

    #[test]
    fn unknown_text_anywhere() {
        // Garble in the middle or at the head, next to sure CW words.
        assert_eq!(run("tnxxqrfercall"), "tnx xqr fer call");
        assert_eq!(run("ur rst 5nn5nntnxqsobgehpecuagn"), "ur rst 5nn 5nn tnx qso bge hpe cuagn");
        assert_eq!(run("glqzwpserpt"), "glqzw pse rpt");
        assert_eq!(run("eeieit cqcqdeja1abck"), "eeieit cq cq de ja1abc k");
        assert_eq!(letters("tnxxqrfercall").1, "tnx xqr fer call");
        // English: suffixes, short words and a single sure word don't split it.
        let words = "geomagnetic detestable doorstop patchwork logbook earthwork relapse robustness longbow dragnet";
        assert_eq!(run(words), words);
        // Heavy garble: one QSO word that is no English is enough to split it out.
        assert_eq!(run("xkpsetnvq ietnx5nnqz emqsoett qrzpsebkxxk"), "xk pse tnvq ie tnx 5nn qz em qso ett qrz pse bkxxk");
        assert_eq!(letters("ietnx5nnqz").0[6], "ie tnx 5n");
        let english = "first understand collapse glimpse magnetic diagnose dragnet wxsunnytemp20c";
        assert_eq!(run(english), english);
        // A known call stays whole.
        let calls = |c: &str| c == "SN55DIG" || c == "OH73ELK";
        let v: Vec<(char, f32)> = "sn55dig oh73elk".chars().map(|c| (c, 5.0)).collect();
        assert_eq!(split_words(&v, &calls).iter().map(|c| c.0).collect::<String>(), "sn55dig oh73elk");
    }

    #[test]
    fn rigs() {
        assert_eq!(run("rigicom7300 rigic7300es rigisyaesu knwdts590 urrigisic7300"), "rig icom 7300 rig ic7300 es rig is yaesu knwd ts590 ur rig is ic7300");
        assert_eq!(run("rigft991a rigk3 rigftdx101mp vibroplexbug"), "rig ft991a rig k3 rig ftdx101mp vibroplex bug");
        // Models stay one word; special-event calls aren't models.
        assert_eq!(run("ic7300 ft991 ts590 k3 ft8 dm50ant hf15dxk"), "ic7300 ft991 ts590 k3 ft8 dm50ant hf15dxk");
    }

    #[test]
    fn k_at_the_end() {
        assert_eq!(run("hwk btuk 73tuk 5nnk psek fbkn"), "hw k btu k 73 tu k 5nn k pse k fb kn");
        assert_eq!(run("mynamemasak namemark namejack"), "my name masa k name mark name jack");
        assert_eq!(run("back luck work wrk clk ask"), "back luck work wrk clk ask");
        // A call known to end in K keeps it.
        assert_eq!(run("deja1abck dew1awk"), "de ja1abc k de w1awk");
    }

    #[test]
    fn callsigns() {
        let v: Vec<(char, f32)> = "cq de yb1jcd, g0abc/p 599 t8t e5e w1aw>".chars().map(|c| (c, 5.0)).collect();
        let calls = find_calls(&v);
        assert_eq!(calls.iter().map(|c| c.2.as_str()).collect::<Vec<_>>(), ["YB1JCD", "G0ABC/P", "W1AW"]);
        assert_eq!((calls[0].0, calls[0].1), (6, 12));
    }

    fn plain(s: &str) -> String {
        let v: Vec<(char, f32)> = s.chars().map(|c| (c, 5.0)).collect();
        split_words(&v, &|_| false).iter().map(|c| c.0).collect()
    }

    #[test]
    fn call_ending_in_k() {
        // BG7SSK calling CQ (2026-12-07): the call comes again straight after its K, and
        // before PSE K, so that K is part of it; one letter off it (SG7SSK) keeps it too.
        assert_eq!(plain("?agn? cqcqdebg7ssk sg7sskpsek cqcqdebg7 iskbg7sskbg7sskp se"), "?agn? cq cq de bg7ssk sg7ssk pse k cq cq de bg7isk bg7ssk bg7ssk pse");
        assert_eq!(plain("cq cq de bg7ss k sg7ss k pse k"), "cq cq de bg7ssk sg7ssk pse k");
        assert_eq!(plain("cqcqdebg7 isk bg7sskb g7sskp se"), "cqcqdebg7 is k bg7ssk bg7ssk pse");
        assert_eq!(plain("cq cq de bg7ssk bg7ssk k"), "cq cq de bg7ssk bg7ssk k");
        // A K that ends the over stays one: once only, an over repeated (CQ again after the
        // K), or the call also heard without the K.
        assert_eq!(plain("deja1abck"), "de ja1abc k");
        assert_eq!(plain("cqdeja1abck cqdeja1abck deja1abck ja1abcde9v1zv"), "cq de ja1abc k cq de ja1abc k de ja1abc k ja1abc de 9v1zv");
        assert_eq!(plain("deja1abck ja1abck pse ja1abc de 9v1zv"), "de ja1abc k ja1abc k pse ja1abc de 9v1zv");
    }

    #[test]
    fn rig_models_and_figures() {
        assert_eq!(
            plain("rigic705 rigic7610 rigic9700 rigic7851 rigft991 rigft991a rigft710 rigftdx10 rigftdx101 rigft891 rigft817 rigft818"),
            "rig ic705 rig ic7610 rig ic9700 rig ic7851 rig ft991 rig ft991a rig ft710 rig ftdx10 rig ftdx101 rig ft891 rig ft817 rig ft818"
        );
        assert_eq!(plain("rigk3 rigk3s rigk4 rigkx2 rigkx3 rigts590 rigts890 rigts990 rigflex6600 rigsunsdr"), "rig k3 rig k3s rig k4 rig kx2 rig kx3 rig ts590 rig ts890 rig ts990 rig flex 6600 rig sunsdr");
        // IC sent twice, then the figures parted by a long gap (test5, 2026-12-07).
        assert_eq!(plain("my rig / ici c 73 00 = mypwr"), "my rig / ic ic 7300 = my pwr");
        assert_eq!(plain("rig 73 00 ic 7 300 ft 99 1"), "rig 7300 ic 7300 ft 991");
        // 73 on its own is best regards.
        assert_eq!(plain("73 00 tu 73 73 de 73 01 gl 73 es"), "73 00 tu 73 73 de 73 01 gl 73 es");
    }

    #[test]
    fn words_sent_twice() {
        // An over to a weak station, every word twice (test5, 2026-12-07).
        assert_eq!(
            plain("grur ur rig rigokok my myrig / ici c 73 00 = mypwr is50w 50w /ant dpdp bk"),
            "gr ur ur rig rig ok ok my my rig / ic ic 7300 = my pwr is 50w 50w / ant dp dp bk"
        );
        assert_eq!(plain("p se k c q de"), "pse k cq de");
        // Words that are whole stay so; English isn't taken apart.
        assert_eq!(plain("haha coco dodo /p contests phantom four ur ant"), "haha coco dodo /p contests phantom four ur ant");
        assert_eq!(plain("island issue is50w isk"), "island issue is 50w is k");
    }

    #[test]
    fn left_whole() {
        for s in ["cq dx de yb1jcd", "first modes desk best model", "dl1qso g0qsl/p es5tv ur3qsb de1abc", "15995", "w1aw/4 vp8/g0abc", "cu", ""] {
            assert_eq!(run(s), s);
        }
    }
}

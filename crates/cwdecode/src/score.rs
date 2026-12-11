//! Character error rate, as SDRainer measures it so the numbers compare.

/// Smallest edit distance between `expected` and any part of `actual`.
pub fn best_match_distance(expected: &str, actual: &str) -> usize {
    let a: Vec<char> = expected.chars().collect();
    let b: Vec<char> = actual.chars().collect();
    if a.is_empty() {
        return 0;
    }
    let mut prev = vec![0usize; b.len() + 1];
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = (a[i - 1] != b[j - 1]) as usize;
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    *prev.iter().min().unwrap()
}

/// Plain edit distance.
pub fn distance(expected: &str, actual: &str) -> usize {
    let a: Vec<char> = expected.chars().collect();
    let b: Vec<char> = actual.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = (a[i - 1] != b[j - 1]) as usize;
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Error rate of a transcription made of overs (one per line), each matched to its best
/// part of `actual`. Returns (changes, characters).
pub fn overs_error(overs: &[String], actual: &str) -> (usize, usize) {
    let actual = normalize(actual);
    let mut ch = 0;
    let mut n = 0;
    for o in overs {
        ch += best_match_distance(o, &actual);
        n += o.chars().count();
    }
    (ch, n)
}

pub fn normalize(s: &str) -> String {
    s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

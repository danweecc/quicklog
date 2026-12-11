//! The Morse code table, as a tree indexed by a small code number.
//!
//! A code is a `u8` that starts at 1 (empty) and takes one bit per element: 0 for a dit,
//! 1 for a dah. `.-` (A) is 0b101. Seven elements fit, which covers every character used
//! on the air.

pub const EMPTY: u8 = 1;
pub const MAX_ELEMENTS: u32 = 7;

/// (character, code as dots and dashes). Prosigns use one rune each (see [`prosign`]).
/// CL, HH and SOS are longer than seven elements and are not decoded as prosigns; AA is
/// left out because it is easily a run-together A A.
pub const TABLE: &[(char, &str)] = &[
    ('a', ".-"), ('b', "-..."), ('c', "-.-."), ('d', "-.."), ('e', "."), ('f', "..-."),
    ('g', "--."), ('h', "...."), ('i', ".."), ('j', ".---"), ('k', "-.-"), ('l', ".-.."),
    ('m', "--"), ('n', "-."), ('o', "---"), ('p', ".--."), ('q', "--.-"), ('r', ".-."),
    ('s', "..."), ('t', "-"), ('u', "..-"), ('v', "...-"), ('w', ".--"), ('x', "-..-"),
    ('y', "-.--"), ('z', "--.."),
    ('0', "-----"), ('1', ".----"), ('2', "..---"), ('3', "...--"), ('4', "....-"),
    ('5', "....."), ('6', "-...."), ('7', "--..."), ('8', "---.."), ('9', "----."),
    ('?', "..--.."), ('/', "-..-."), ('.', ".-.-.-"), (',', "--..--"), ('-', "-....-"),
    ('+', ".-.-."), ('=', "-...-"), ('(', "-.--."), ('%', "...-."), ('>', "...-.-"),
    ('&', ".-..."), ('~', "-...-.-"),
];

/// The letters of a prosign rune, shown with a bar over them: AR, BT, KN, SK, AS, VE, BK.
pub fn prosign(ch: char) -> Option<&'static str> {
    Some(match ch {
        '+' => "AR",
        '=' => "BT",
        '(' => "KN",
        '>' => "SK",
        '&' => "AS",
        '%' => "VE",
        '~' => "BK",
        _ => return None,
    })
}

pub fn encode(pattern: &str) -> u8 {
    pattern.chars().fold(EMPTY, |c, e| (c << 1) | (e == '-') as u8)
}

pub fn append(code: u8, dah: bool) -> Option<u8> {
    if element_count(code) >= MAX_ELEMENTS {
        return None;
    }
    Some((code << 1) | dah as u8)
}

pub fn element_count(code: u8) -> u32 {
    7 - code.leading_zeros()
}

/// Lookup tables over all 256 codes.
pub struct Tree {
    /// The character of a complete code, if any.
    pub chr: [Option<char>; 256],
    /// True when some character starts with this code (or is it).
    pub prefix: [bool; 256],
    /// Log prior of emitting the character (0 for letters and digits).
    pub prior: [f32; 256],
}

impl Tree {
    pub fn new() -> Tree {
        let mut t = Tree { chr: [None; 256], prefix: [false; 256], prior: [0.0; 256] };
        for &(ch, pat) in TABLE {
            let mut c = EMPTY;
            t.prefix[c as usize] = true;
            for e in pat.chars() {
                c = (c << 1) | (e == '-') as u8;
                t.prefix[c as usize] = true;
            }
            t.chr[c as usize] = Some(ch);
            t.prior[c as usize] = if ch.is_ascii_alphanumeric() {
                0.0
            } else if ch == '?' || ch == '/' {
                -1.0
            } else {
                -3.0
            };
        }
        t
    }

    pub fn char_of(&self, code: u8) -> Option<char> {
        self.chr[code as usize]
    }

    /// Can `code` still grow into a character by appending this element?
    pub fn can_append(&self, code: u8, dah: bool) -> Option<u8> {
        append(code, dah).filter(|&n| self.prefix[n as usize])
    }
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

/// Dots and dashes for a character (lower-cased), for the generator.
pub fn pattern_of(ch: char) -> Option<&'static str> {
    let ch = ch.to_ascii_lowercase();
    TABLE.iter().find(|(c, _)| *c == ch).map(|(_, p)| *p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tree() {
        let t = Tree::new();
        assert_eq!(t.char_of(encode(".-")), Some('a'));
        assert_eq!(t.char_of(encode("-----")), Some('0'));
        assert!(t.can_append(encode("-----"), true).is_none());
        assert_eq!(element_count(encode("...-.-")), 6);
    }
}

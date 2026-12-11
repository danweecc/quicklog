//! Mode tables. Each transmitted line is a list of tones and scans; times in seconds.
//!
//! Timings follow the published specifications (JL Barber, "Proposal for SSTV mode
//! specifications", Dayton 2000; PD modes by Paul Turner G4IJE and Don Rotier K0HEO).

use crate::{BLACK_HZ, SYNC_HZ};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chan {
    R,
    G,
    B,
    /// Luminance of the line's (first) row.
    Y,
    /// Luminance of the second row (PD sends two rows per line).
    Y2,
    /// R-Y.
    Cr,
    /// B-Y.
    Cb,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Tone { hz: f32, s: f64 },
    Scan { chan: Chan, s: f64 },
}

impl Seg {
    pub fn secs(&self) -> f64 {
        match *self {
            Seg::Tone { s, .. } | Seg::Scan { s, .. } => s,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Martin,
    Scottie,
    Robot36,
    Robot72,
    Pd,
    /// Weather fax (see [`crate::wefax`]): one grey scan per line, no sync pulses, any
    /// number of lines. Not in [`MODES`].
    Fax,
}

#[derive(Debug, PartialEq)]
pub struct Mode {
    pub name: &'static str,
    pub short: &'static str,
    pub vis: u8,
    pub family: Family,
    pub width: usize,
    /// Picture rows.
    pub height: usize,
    /// One scan of one colour, s.
    pub scan_s: f64,
}

const MS: f64 = 1e-3;

pub static MODES: &[Mode] = &[
    Mode { name: "Martin 1", short: "M1", vis: 44, family: Family::Martin, width: 320, height: 256, scan_s: 146.432 * MS },
    Mode { name: "Martin 2", short: "M2", vis: 40, family: Family::Martin, width: 320, height: 256, scan_s: 73.216 * MS },
    Mode { name: "Scottie 1", short: "S1", vis: 60, family: Family::Scottie, width: 320, height: 256, scan_s: 138.240 * MS },
    Mode { name: "Scottie 2", short: "S2", vis: 56, family: Family::Scottie, width: 320, height: 256, scan_s: 88.064 * MS },
    Mode { name: "Scottie DX", short: "SDX", vis: 76, family: Family::Scottie, width: 320, height: 256, scan_s: 345.600 * MS },
    Mode { name: "Robot 36", short: "R36", vis: 8, family: Family::Robot36, width: 320, height: 240, scan_s: 88.0 * MS },
    Mode { name: "Robot 72", short: "R72", vis: 12, family: Family::Robot72, width: 320, height: 240, scan_s: 138.0 * MS },
    Mode { name: "PD 50", short: "PD50", vis: 93, family: Family::Pd, width: 320, height: 256, scan_s: 91.520 * MS },
    Mode { name: "PD 90", short: "PD90", vis: 99, family: Family::Pd, width: 320, height: 256, scan_s: 170.240 * MS },
    Mode { name: "PD 120", short: "PD120", vis: 95, family: Family::Pd, width: 640, height: 496, scan_s: 121.600 * MS },
    Mode { name: "PD 160", short: "PD160", vis: 98, family: Family::Pd, width: 512, height: 400, scan_s: 195.584 * MS },
    Mode { name: "PD 180", short: "PD180", vis: 96, family: Family::Pd, width: 640, height: 496, scan_s: 183.040 * MS },
    Mode { name: "PD 240", short: "PD240", vis: 97, family: Family::Pd, width: 640, height: 496, scan_s: 244.480 * MS },
    Mode { name: "PD 290", short: "PD290", vis: 94, family: Family::Pd, width: 800, height: 616, scan_s: 228.800 * MS },
];

pub fn by_vis(code: u8) -> Option<&'static Mode> {
    MODES.iter().find(|m| m.vis == code)
}

/// WeFax: lines per minute 60, 90, 120 and 240 at index of cooperation 576 (1810
/// pixels a line) and 288 (905). `scan_s` is the line period; `height` is 0, as a chart
/// is as long as it is sent.
pub static FAX_MODES: &[Mode] = &[
    Mode { name: "WeFax 60/576", short: "FAX60", vis: 0, family: Family::Fax, width: 1810, height: 0, scan_s: 1.0 },
    Mode { name: "WeFax 90/576", short: "FAX90", vis: 0, family: Family::Fax, width: 1810, height: 0, scan_s: 60.0 / 90.0 },
    Mode { name: "WeFax 120/576", short: "FAX120", vis: 0, family: Family::Fax, width: 1810, height: 0, scan_s: 0.5 },
    Mode { name: "WeFax 240/576", short: "FAX240", vis: 0, family: Family::Fax, width: 1810, height: 0, scan_s: 0.25 },
    Mode { name: "WeFax 60/288", short: "FAX60-288", vis: 0, family: Family::Fax, width: 905, height: 0, scan_s: 1.0 },
    Mode { name: "WeFax 90/288", short: "FAX90-288", vis: 0, family: Family::Fax, width: 905, height: 0, scan_s: 60.0 / 90.0 },
    Mode { name: "WeFax 120/288", short: "FAX120-288", vis: 0, family: Family::Fax, width: 905, height: 0, scan_s: 0.5 },
    Mode { name: "WeFax 240/288", short: "FAX240-288", vis: 0, family: Family::Fax, width: 905, height: 0, scan_s: 0.25 },
];

/// An SSTV or WeFax mode by name or short name.
pub fn by_name(name: &str) -> Option<&'static Mode> {
    MODES.iter().chain(FAX_MODES).find(|m| m.name.eq_ignore_ascii_case(name) || m.short.eq_ignore_ascii_case(name))
}

/// The WeFax mode for `lpm` lines a minute and index of cooperation `ioc` (576 or 288).
pub fn fax(lpm: u32, ioc: u32) -> Option<&'static Mode> {
    FAX_MODES.iter().find(|m| m.lpm() == lpm && m.ioc() == ioc)
}

fn t(hz: f32, ms: f64) -> Seg {
    Seg::Tone { hz, s: ms * MS }
}

impl Mode {
    pub fn is_fax(&self) -> bool {
        self.family == Family::Fax
    }

    /// WeFax lines per minute (0 for SSTV).
    pub fn lpm(&self) -> u32 {
        if self.is_fax() {
            (60.0 / self.scan_s).round() as u32
        } else {
            0
        }
    }

    /// WeFax index of cooperation (0 for SSTV).
    pub fn ioc(&self) -> u32 {
        match (self.is_fax(), self.width) {
            (false, _) => 0,
            (true, 905) => 288,
            (true, _) => 576,
        }
    }

    /// Transmitted lines (PD sends two rows per line).
    pub fn lines(&self) -> usize {
        if self.family == Family::Pd {
            self.height / 2
        } else {
            self.height
        }
    }

    /// Tones sent once between the VIS header and the first line (Scottie's starting sync).
    pub fn preamble(&self) -> Vec<Seg> {
        match self.family {
            Family::Scottie => vec![t(SYNC_HZ, 9.0)],
            _ => vec![],
        }
    }

    pub fn preamble_s(&self) -> f64 {
        self.preamble().iter().map(Seg::secs).sum()
    }

    /// The segments of transmitted line `n`.
    pub fn segs(&self, n: usize) -> Vec<Seg> {
        let sc = |chan| Seg::Scan { chan, s: self.scan_s };
        let half = |chan| Seg::Scan { chan, s: self.scan_s / 2.0 };
        match self.family {
            Family::Martin => vec![
                t(SYNC_HZ, 4.862),
                t(BLACK_HZ, 0.572),
                sc(Chan::G),
                t(BLACK_HZ, 0.572),
                sc(Chan::B),
                t(BLACK_HZ, 0.572),
                sc(Chan::R),
                t(BLACK_HZ, 0.572),
            ],
            Family::Scottie => vec![
                t(BLACK_HZ, 1.5),
                sc(Chan::G),
                t(BLACK_HZ, 1.5),
                sc(Chan::B),
                t(SYNC_HZ, 9.0),
                t(BLACK_HZ, 1.5),
                sc(Chan::R),
            ],
            // Even lines carry R-Y after a 1500 Hz separator, odd lines B-Y after 2300 Hz.
            Family::Robot36 => {
                let (sep, chan) = if n % 2 == 0 { (1500.0, Chan::Cr) } else { (2300.0, Chan::Cb) };
                vec![t(SYNC_HZ, 9.0), t(BLACK_HZ, 3.0), sc(Chan::Y), t(sep, 4.5), t(1900.0, 1.5), half(chan)]
            }
            Family::Robot72 => vec![
                t(SYNC_HZ, 9.0),
                t(BLACK_HZ, 3.0),
                sc(Chan::Y),
                t(1500.0, 4.5),
                t(1900.0, 1.5),
                half(Chan::Cr),
                t(2300.0, 4.5),
                t(1900.0, 1.5),
                half(Chan::Cb),
            ],
            Family::Pd => vec![t(SYNC_HZ, 20.0), t(BLACK_HZ, 2.08), sc(Chan::Y), sc(Chan::Cr), sc(Chan::Cb), sc(Chan::Y2)],
            Family::Fax => vec![sc(Chan::Y)],
        }
    }

    /// Length of a line, s.
    pub fn line_s(&self) -> f64 {
        self.segs(0).iter().map(Seg::secs).sum()
    }

    /// Where the line's sync pulse starts and how long it is, s.
    pub fn sync(&self) -> (f64, f64) {
        let mut at = 0.0;
        for s in self.segs(0) {
            if let Seg::Tone { hz, s } = s {
                if hz == SYNC_HZ {
                    return (at, s);
                }
            }
            at += s.secs();
        }
        // WeFax has none (lines are placed from the phasing signal).
        (0.0, 0.0)
    }

    /// Whole transmission after the VIS header, s.
    pub fn duration_s(&self) -> f64 {
        self.preamble_s() + self.line_s() * self.lines() as f64
    }

    /// The picture rows line `n` writes for `chan`.
    pub fn rows(&self, n: usize, chan: Chan) -> std::ops::Range<usize> {
        match (self.family, chan) {
            (Family::Pd, Chan::Y) => 2 * n..2 * n + 1,
            (Family::Pd, Chan::Y2) => 2 * n + 1..2 * n + 2,
            (Family::Pd, _) => 2 * n..2 * n + 2,
            // Robot 36 chroma is shared by a pair of rows.
            (Family::Robot36, Chan::Cr | Chan::Cb) => (n & !1)..((n & !1) + 2).min(self.height),
            _ => n..n + 1,
        }
    }

    /// The picture uses Y, R-Y, B-Y (else R, G, B).
    pub fn is_ycc(&self) -> bool {
        matches!(self.family, Family::Robot36 | Family::Robot72 | Family::Pd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_times_match_the_specs() {
        let want = [
            ("M1", 446.446),
            ("M2", 226.798),
            ("S1", 428.22),
            ("S2", 277.692),
            ("SDX", 1050.3),
            ("R36", 150.0),
            ("R72", 300.0),
            ("PD50", 388.16),
            ("PD90", 703.04),
            ("PD120", 508.48),
            ("PD160", 804.416),
            ("PD180", 754.24),
            ("PD240", 1000.0),
            ("PD290", 937.28),
        ];
        for (n, ms) in want {
            let m = by_name(n).unwrap();
            assert!((m.line_s() * 1000.0 - ms).abs() < 0.001, "{n}: {}", m.line_s() * 1000.0);
            assert_eq!(m.line_s(), m.segs(1).iter().map(Seg::secs).sum::<f64>(), "{n}");
        }
        // Approximate whole-picture times people quote.
        assert!((by_name("S1").unwrap().duration_s() - 109.6).abs() < 0.1);
        assert!((by_name("M1").unwrap().duration_s() - 114.3).abs() < 0.1);
        assert!((by_name("PD120").unwrap().duration_s() - 126.1).abs() < 0.1);
        assert!((by_name("R36").unwrap().duration_s() - 36.0).abs() < 0.1);
    }
}

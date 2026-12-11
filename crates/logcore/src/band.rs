//! Amateur bands (ADIF band names) and frequency → band lookup.

/// (name, low kHz, high kHz)
pub const BANDS: &[(&str, f64, f64)] = &[
    ("2190m", 135.7, 137.8),
    ("630m", 472.0, 479.0),
    ("160m", 1800.0, 2000.0),
    ("80m", 3500.0, 4000.0),
    ("60m", 5060.0, 5450.0),
    ("40m", 7000.0, 7300.0),
    ("30m", 10100.0, 10150.0),
    ("20m", 14000.0, 14350.0),
    ("17m", 18068.0, 18168.0),
    ("15m", 21000.0, 21450.0),
    ("12m", 24890.0, 24990.0),
    ("10m", 28000.0, 29700.0),
    ("6m", 50000.0, 54000.0),
    ("4m", 70000.0, 71000.0),
    ("2m", 144000.0, 148000.0),
    ("1.25m", 222000.0, 225000.0),
    ("70cm", 420000.0, 450000.0),
    ("23cm", 1240000.0, 1300000.0),
    ("13cm", 2300000.0, 2450000.0),
];

/// The usual HF contest/DX bands shown in the band grid.
pub const MAIN_BANDS: &[&str] = &[
    "160m", "80m", "60m", "40m", "30m", "20m", "17m", "15m", "12m", "10m", "6m", "2m", "70cm",
];

pub fn band_for_khz(khz: f64) -> Option<&'static str> {
    BANDS
        .iter()
        .find(|(_, lo, hi)| khz >= *lo && khz <= *hi)
        .map(|(n, _, _)| *n)
}

/// Index of a band in [`BANDS`] (for compact bitsets).
pub fn band_index(name: &str) -> Option<usize> {
    BANDS.iter().position(|(n, _, _)| n.eq_ignore_ascii_case(name))
}

/// Default mode for a frequency when the radio doesn't say (used for spots).
pub fn guess_mode(khz: f64) -> &'static str {
    let ft8 = [1840.0, 3573.0, 5357.0, 7074.0, 10136.0, 14074.0, 18100.0, 21074.0, 24915.0, 28074.0, 50313.0];
    if ft8.iter().any(|f| (khz - f).abs() < 3.0) {
        return "FT8";
    }
    let cw_top = [1840.0, 3600.0, 5354.0, 7040.0, 10150.0, 14070.0, 18095.0, 21070.0, 24915.0, 28070.0, 50100.0];
    if let Some(i) = BANDS.iter().position(|(_, lo, hi)| khz >= *lo && khz <= *hi) {
        let idx = i.saturating_sub(2).min(cw_top.len() - 1);
        if khz < cw_top[idx] {
            return "CW";
        }
        return if khz < 10000.0 { "LSB" } else { "USB" };
    }
    "USB"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bands() {
        assert_eq!(band_for_khz(14074.0), Some("20m"));
        assert_eq!(band_for_khz(7010.0), Some("40m"));
        assert_eq!(band_for_khz(9000.0), None);
        assert_eq!(guess_mode(14074.0), "FT8");
        assert_eq!(guess_mode(14025.0), "CW");
        assert_eq!(guess_mode(14200.0), "USB");
        assert_eq!(guess_mode(7150.0), "LSB");
    }
}

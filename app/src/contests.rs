//! Contest presets: what each major contest's exchange is, from the point of view of a
//! DX station outside North America (9V1ZV). Exchanges are the published rules' standard
//! exchanges; the RST is sent as usual in the report fields.
//!
//! In a sent-exchange template, {MYCQZ} {MYITUZ} {MYPWR} {MYNAME} {MYGRID4} are filled from
//! the station settings.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rcvd {
    /// The other station sends a serial number (ADIF SRX).
    Serial,
    /// Something else (zone, state, age...), stored as ADIF SRX_STRING.
    Text(&'static str),
}

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    /// Send a running serial number.
    pub serial: bool,
    /// What we send besides the report/serial (template).
    pub sent: &'static str,
    pub rcvd: Rcvd,
    /// One-line reminder of the exchange.
    pub exchange: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset { id: "CQ-WW-CW", name: "CQ World Wide DX (CW)", serial: false, sent: "{MYCQZ}", rcvd: Rcvd::Text("CQ zone"), exchange: "RST + CQ zone" },
    Preset { id: "CQ-WW-SSB", name: "CQ World Wide DX (SSB)", serial: false, sent: "{MYCQZ}", rcvd: Rcvd::Text("CQ zone"), exchange: "RS + CQ zone" },
    Preset { id: "CQ-WW-RTTY", name: "CQ World Wide DX (RTTY)", serial: false, sent: "{MYCQZ}", rcvd: Rcvd::Text("CQ zone (+state)"), exchange: "RST + CQ zone (W/VE add state)" },
    Preset { id: "CQ-WPX-CW", name: "CQ WPX (CW)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RST + serial" },
    Preset { id: "CQ-WPX-SSB", name: "CQ WPX (SSB)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RS + serial" },
    Preset { id: "CQ-WPX-RTTY", name: "CQ WPX (RTTY)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RST + serial" },
    Preset { id: "CQ-160-CW", name: "CQ 160m (CW)", serial: false, sent: "{MYCQZ}", rcvd: Rcvd::Text("Zone / state"), exchange: "RST + CQ zone (W/VE send state)" },
    Preset { id: "CQ-160-SSB", name: "CQ 160m (SSB)", serial: false, sent: "{MYCQZ}", rcvd: Rcvd::Text("Zone / state"), exchange: "RS + CQ zone (W/VE send state)" },
    Preset { id: "WW-DIGI", name: "World Wide Digi DX (FT4/FT8)", serial: false, sent: "{MYGRID4}", rcvd: Rcvd::Text("Grid"), exchange: "4-character grid" },
    Preset { id: "ARRL-DX-CW", name: "ARRL International DX (CW)", serial: false, sent: "{MYPWR}", rcvd: Rcvd::Text("State / prov"), exchange: "DX: RST + power; work W/VE only, they send state/province" },
    Preset { id: "ARRL-DX-SSB", name: "ARRL International DX (SSB)", serial: false, sent: "{MYPWR}", rcvd: Rcvd::Text("State / prov"), exchange: "DX: RS + power; work W/VE only, they send state/province" },
    Preset { id: "ARRL-10", name: "ARRL 10 Meter", serial: true, sent: "", rcvd: Rcvd::Text("Serial / state"), exchange: "DX: RST + serial; W/VE send state" },
    Preset { id: "ARRL-RTTY", name: "ARRL RTTY Roundup", serial: true, sent: "", rcvd: Rcvd::Text("Serial / state"), exchange: "DX: RST + serial; W/VE send state/province" },
    Preset { id: "IARU-HF", name: "IARU HF World Championship", serial: false, sent: "{MYITUZ}", rcvd: Rcvd::Text("ITU zone / society"), exchange: "RST + ITU zone (HQ stations send society)" },
    Preset { id: "JIDX-CW", name: "Japan International DX (CW)", serial: false, sent: "{MYCQZ}", rcvd: Rcvd::Text("Prefecture"), exchange: "Non-JA: RST + CQ zone; work JA only, they send prefecture #" },
    Preset { id: "JIDX-SSB", name: "Japan International DX (SSB)", serial: false, sent: "{MYCQZ}", rcvd: Rcvd::Text("Prefecture"), exchange: "Non-JA: RS + CQ zone; work JA only, they send prefecture #" },
    Preset { id: "ALL-ASIAN-DX-CW", name: "JARL All Asian DX (CW)", serial: false, sent: "", rcvd: Rcvd::Text("Age"), exchange: "RST + operator's age (Asian stations work outside Asia)" },
    Preset { id: "ALL-ASIAN-DX-PHONE", name: "JARL All Asian DX (Phone)", serial: false, sent: "", rcvd: Rcvd::Text("Age"), exchange: "RS + operator's age" },
    Preset { id: "OCEANIA-DX-CW", name: "Oceania DX (CW)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RST + serial" },
    Preset { id: "OCEANIA-DX-SSB", name: "Oceania DX (SSB)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RS + serial" },
    Preset { id: "AP-SPRINT", name: "Asia-Pacific Sprint", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RST + serial" },
    Preset { id: "DARC-WAEDC-CW", name: "WAE DX (CW)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RST + serial (QTCs not logged here)" },
    Preset { id: "DARC-WAEDC-SSB", name: "WAE DX (SSB)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RS + serial (QTCs not logged here)" },
    Preset { id: "SAC-CW", name: "Scandinavian Activity (CW)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RST + serial; work Scandinavia" },
    Preset { id: "SAC-SSB", name: "Scandinavian Activity (SSB)", serial: true, sent: "", rcvd: Rcvd::Serial, exchange: "RS + serial; work Scandinavia" },
    Preset { id: "RDXC", name: "Russian DX", serial: true, sent: "", rcvd: Rcvd::Text("Serial / oblast"), exchange: "RST + serial; Russians send oblast" },
    Preset { id: "HA-DX", name: "Hungarian DX", serial: true, sent: "", rcvd: Rcvd::Text("Serial / county"), exchange: "RST + serial; HA send county" },
    Preset { id: "NAQP-CW", name: "North American QSO Party (CW)", serial: false, sent: "{MYNAME}", rcvd: Rcvd::Text("Name + state"), exchange: "Name (+ state for North America)" },
    Preset { id: "NAQP-SSB", name: "North American QSO Party (SSB)", serial: false, sent: "{MYNAME}", rcvd: Rcvd::Text("Name + state"), exchange: "Name (+ state for North America)" },
    Preset { id: "CWOPS-CWT", name: "CWops CWT", serial: false, sent: "{MYNAME} DX", rcvd: Rcvd::Text("Name + member #"), exchange: "Name + member number (non-members: country/state)" },
];

pub fn find(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id.eq_ignore_ascii_case(id.trim()))
}

/// Fill a sent-exchange template from the station details.
pub fn fill(template: &str, cqz: Option<u32>, ituz: Option<u32>, power_w: f64, name: &str, grid: &str) -> String {
    let pwr = if power_w >= 1000.0 { "KW".to_string() } else if power_w > 0.0 { format!("{}", power_w.round() as i64) } else { String::new() };
    template
        .replace("{MYCQZ}", &cqz.map(|z| format!("{z:02}")).unwrap_or_default())
        .replace("{MYITUZ}", &ituz.map(|z| format!("{z:02}")).unwrap_or_default())
        .replace("{MYPWR}", &pwr)
        .replace("{MYNAME}", &name.split_whitespace().next().unwrap_or("").to_ascii_uppercase())
        .replace("{MYGRID4}", &grid.chars().take(4).collect::<String>().to_ascii_uppercase())
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets() {
        assert_eq!(fill(find("CQ-WW-CW").unwrap().sent, Some(28), Some(54), 100.0, "John Smith", "FN31pr"), "28");
        assert_eq!(fill(find("IARU-HF").unwrap().sent, Some(28), Some(54), 100.0, "", ""), "54");
        assert_eq!(fill(find("ARRL-DX-CW").unwrap().sent, None, None, 1500.0, "", ""), "KW");
        assert_eq!(fill(find("NAQP-CW").unwrap().sent, None, None, 0.0, "John Smith", ""), "JOHN");
        assert_eq!(fill(find("WW-DIGI").unwrap().sent, None, None, 0.0, "", "FN31pr"), "FN31");
        assert!(find("cq-wpx-cw").unwrap().serial);
        // every preset id is unique
        let mut ids: Vec<_> = PRESETS.iter().map(|p| p.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), PRESETS.len());
    }
}

/// Cabrillo 3.0 log for contest submission. `qsos` oldest first.
pub fn cabrillo(contest_id: &str, qsos: &[logcore::Qso], st: &crate::settings::Station) -> String {
    let mode_of = |m: &str| match logcore::model::ModeClass::of(m) {
        logcore::model::ModeClass::Cw => "CW",
        logcore::model::ModeClass::Phone => "PH",
        logcore::model::ModeClass::Digital => if m.eq_ignore_ascii_case("RTTY") { "RY" } else { "DG" },
    };
    let modes: std::collections::BTreeSet<&str> = qsos.iter().map(|q| mode_of(&q.mode)).collect();
    let cat_mode = if modes.len() == 1 {
        match *modes.iter().next().unwrap() { "PH" => "SSB", "RY" => "RTTY", "DG" => "DIGI", m => m }
    } else {
        "MIXED"
    };
    let power = if st.power_w > 100.0 { "HIGH" } else if st.power_w > 5.0 { "LOW" } else { "QRP" };
    let mut o = String::new();
    o.push_str("START-OF-LOG: 3.0\n");
    o.push_str(&format!("CONTEST: {contest_id}\n"));
    o.push_str(&format!("CALLSIGN: {}\n", st.callsign));
    o.push_str("CATEGORY-OPERATOR: SINGLE-OP\nCATEGORY-ASSISTED: NON-ASSISTED\nCATEGORY-BAND: ALL\n");
    o.push_str(&format!("CATEGORY-MODE: {cat_mode}\nCATEGORY-POWER: {power}\nCATEGORY-TRANSMITTER: ONE\n"));
    o.push_str("CLAIMED-SCORE: \n");
    o.push_str(&format!("OPERATORS: {}\n", if st.operator.is_empty() { &st.callsign } else { &st.operator }));
    o.push_str(&format!("NAME: {}\n", st.name));
    o.push_str("LOCATION: DX\n");
    if !st.grid.is_empty() {
        o.push_str(&format!("GRID-LOCATOR: {}\n", st.grid.chars().take(4).collect::<String>().to_ascii_uppercase()));
    }
    o.push_str(&format!("CREATED-BY: QuickLog {}\n", env!("CARGO_PKG_VERSION")));
    for q in qsos {
        let freq = q.freq_khz.map(|f| format!("{:.0}", f)).unwrap_or_else(|| q.band.clone());
        let sent = [q.extra.get("STX").cloned().map(|s| format!("{:0>3}", s)), q.extra.get("STX_STRING").cloned()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        let rcvd = [q.extra.get("SRX").cloned().map(|s| format!("{:0>3}", s)), q.extra.get("SRX_STRING").cloned()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        o.push_str(&format!(
            "QSO: {:>5} {} {} {} {:<13} {:>3} {:<6} {:<13} {:>3} {:<6} 0\n",
            freq,
            mode_of(&q.mode),
            q.start.format("%Y-%m-%d"),
            q.start.format("%H%M"),
            if q.station_call.is_empty() { &st.callsign } else { &q.station_call },
            q.rst_sent,
            sent,
            q.call,
            q.rst_rcvd,
            rcvd
        ));
    }
    o.push_str("END-OF-LOG:\n");
    o
}

#[cfg(test)]
mod cab_tests {
    #[test]
    fn cabrillo_lines() {
        let st = crate::settings::Station { callsign: "9V1ZV".into(), name: "John".into(), grid: "FN31pr".into(), power_w: 100.0, ..Default::default() };
        let mut q = logcore::Qso {
            call: "JA1ABC".into(),
            start: chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap().and_hms_opt(0, 5, 0).unwrap(),
            band: "20m".into(),
            mode: "CW".into(),
            freq_khz: Some(14025.4),
            rst_sent: "599".into(),
            rst_rcvd: "599".into(),
            ..Default::default()
        };
        q.extra.insert("STX".into(), "7".into());
        q.extra.insert("SRX".into(), "123".into());
        let c = super::cabrillo("CQ-WPX-CW", &[q], &st);
        assert!(c.contains("CATEGORY-POWER: LOW"));
        assert!(c.contains("CATEGORY-MODE: CW"));
        assert!(c.contains("QSO: 14025 CW 2026-11-28 0005 9V1ZV"), "{c}");
        assert!(c.contains(" 599 007    JA1ABC        599 123    0"), "{c}");
        assert!(c.trim_end().ends_with("END-OF-LOG:"));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Cq,
    Itu,
}

/// Contests whose received exchange is the other station's zone, which we can pre-fill
/// from the callsign (still editable). W/VE stations send their state in CQ 160 and
/// CQ WW RTTY instead, so they're not pre-filled there.
pub fn rcvd_zone(id: &str, their_dxcc: Option<u32>) -> Option<Zone> {
    let id = id.trim().to_ascii_uppercase();
    let wve = matches!(their_dxcc, Some(291) | Some(6) | Some(110) | Some(1));
    match id.as_str() {
        "CQ-WW-CW" | "CQ-WW-SSB" => Some(Zone::Cq),
        "CQ-WW-RTTY" | "CQ-160-CW" | "CQ-160-SSB" if !wve => Some(Zone::Cq),
        "IARU-HF" => Some(Zone::Itu),
        _ => None,
    }
}

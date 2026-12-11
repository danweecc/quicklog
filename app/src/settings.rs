//! User settings: one JSON file, a handful of plainly named groups.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub station: Station,
    pub radio: Radio,
    pub lookups: lookup::Credentials,
    pub digital: Digital,
    pub database: Database,
    pub uploads: Uploads,
    pub contest: Contest,
    pub appearance: Appearance,
}

/// Contest logging. When on, the entry form shows serial/exchange fields.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Contest {
    pub enabled: bool,
    /// ADIF CONTEST_ID, e.g. CQ-WW-CW.
    pub contest_id: String,
    /// Send a serial number (STX) that goes up by one after each QSO.
    pub use_serial: bool,
    pub next_serial: u32,
    /// Fixed part of the sent exchange (STX_STRING), e.g. zone or member number.
    pub exchange: String,
    /// Super Check Partial: suggest known contest calls while typing.
    pub super_check: bool,
    /// The operator ended the contest: no "paused" bar. Turning contest mode on again
    /// clears it. The contest ID stays so its log can still be exported.
    pub ended: bool,
}

impl Default for Contest {
    fn default() -> Self {
        Contest { enabled: false, contest_id: String::new(), use_serial: true, next_serial: 1, exchange: String::new(), super_check: true, ended: false }
    }
}

/// Contest IDs (name, ADIF id) from Log4OM's list, if it's installed.
pub fn contest_list() -> Vec<(String, String)> {
    let p = dirs::config_dir().unwrap_or_default().join("Log4OM2").join("contest.csv");
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| {
            let (n, id) = l.split_once(';')?;
            Some((n.trim().to_string(), id.trim().to_string()))
        })
        .collect()
}

/// Uploads to QRZ.com logbook and LoTW. Everything is off until switched on.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Uploads {
    pub qrz_enabled: bool,
    pub qrz_api_key: String,
    pub lotw_enabled: bool,
    pub tqsl_path: String,
    /// TQSL station location name.
    pub lotw_station: String,
    /// Password of the LoTW certificate's key, if one is set.
    pub tqsl_password: String,
    /// When to upload.
    pub realtime: bool,
    pub when_idle: bool,
    pub idle_minutes: u32,
    pub on_close: bool,
    /// Only QSOs on or after this date (YYYY-MM-DD) are uploaded.
    pub from_date: String,
}

impl Default for Uploads {
    fn default() -> Self {
        Uploads {
            qrz_enabled: false,
            qrz_api_key: String::new(),
            lotw_enabled: false,
            tqsl_path: if cfg!(target_os = "macos") {
                "/Applications/TrustedQSL/tqsl.app/Contents/MacOS/tqsl".into()
            } else {
                r"C:\Program Files (x86)\TrustedQSL\tqsl.exe".into()
            },
            lotw_station: String::new(),
            tqsl_password: String::new(),
            realtime: true,
            when_idle: false,
            idle_minutes: 10,
            on_close: true,
            from_date: chrono::Utc::now().format("%Y-%m-%d").to_string(),
        }
    }
}

/// Shared server log (Log4OM's MySQL/MariaDB database).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Database {
    /// Sync with a MySQL/MariaDB server. Off = this PC only.
    pub server_enabled: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub name: String,
    /// Write new/edited/deleted QSOs to the server. Off = read-only.
    pub allow_writes: bool,
    /// Same call/band/mode within this many seconds counts as already logged.
    pub duplicate_window_secs: u32,
    /// How often to pick up QSOs logged by other clients.
    pub sync_every_secs: u32,
}

impl Default for Database {
    fn default() -> Self {
        Database {
            server_enabled: false,
            host: String::new(),
            port: 3306,
            user: String::new(),
            password: String::new(),
            name: "log4om2".into(),
            allow_writes: false,
            duplicate_window_secs: 180,
            sync_every_secs: 60,
        }
    }
}

impl Database {
    pub fn source(&self) -> l4o_import::Source {
        l4o_import::Source {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            password: self.password.clone(),
            database: self.name.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Station {
    pub callsign: String,
    pub operator: String,
    pub grid: String,
    pub name: String,
    pub qth: String,
    pub rig: String,
    pub antenna: String,
    pub power_w: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Macro {
    pub label: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Radio {
    pub tci_enabled: bool,
    /// host:port of ExpertSDR's TCI server
    pub tci_address: String,
    pub cw_speed_wpm: u32,
    /// The macros in use: a working copy of the active set (`macro_sets[active_set]`).
    pub macros: Vec<Macro>,
    /// Named macro sets (Default, Contest, POTA ...), picked from a list on the CW bar.
    pub macro_sets: Vec<MacroSet>,
    /// Name of the set in `macros`.
    pub active_set: String,
    /// Put the callsign of a spot clicked on the ExpertSDR panorama into the entry form.
    pub call_from_spot_click: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MacroSet {
    pub name: String,
    pub macros: Vec<Macro>,
}

fn starter_sets(default: Vec<Macro>) -> Vec<MacroSet> {
    let m = |l: &str, t: &str| Macro { label: l.into(), text: t.into() };
    vec![
        MacroSet { name: "Default".into(), macros: default },
        MacroSet {
            name: "Contest".into(),
            macros: vec![
                m("CQ", "CQ TEST {MYCALL} {MYCALL} TEST"),
                m("Exch", "{CALL} 5NN {EXCH}"),
                m("TU", "TU {MYCALL}"),
                m("My call", "{MYCALL}"),
                m("His call", "{CALL}"),
                m("Repeat", "{EXCH} {EXCH}"),
                m("AGN?", "AGN?"),
                m("NR?", "NR?"),
                m("QRZ?", "QRZ?"),
            ],
        },
        MacroSet {
            name: "POTA".into(),
            macros: vec![
                m("CQ", "CQ POTA CQ POTA DE {MYCALL} {MYCALL} POTA K"),
                m("Answer", "{CALL} GM TU UR 5NN 5NN {MYQTH} BK"),
                m("TU", "TU 73 EE"),
                m("QRZ?", "QRZ? {MYCALL} POTA"),
                m("My call", "{MYCALL}"),
                m("His call", "{CALL}"),
                m("AGN?", "AGN?"),
            ],
        },
    ]
}

impl Radio {
    /// Make sure there is at least one set and the active one exists. Older settings had only
    /// `macros`: those become the "Default" set (plus starter Contest and POTA sets).
    pub fn ensure_sets(&mut self) {
        if self.macro_sets.is_empty() {
            self.macro_sets = starter_sets(self.macros.clone());
            self.active_set = "Default".into();
        }
        if !self.macro_sets.iter().any(|s| s.name == self.active_set) {
            self.active_set = self.macro_sets[0].name.clone();
            self.macros = self.macro_sets[0].macros.clone();
        }
    }

    /// Copy the working macros back into the active set.
    pub fn store_active(&mut self) {
        let (name, macros) = (self.active_set.clone(), self.macros.clone());
        if let Some(s) = self.macro_sets.iter_mut().find(|s| s.name == name) {
            s.macros = macros;
        }
    }

    /// Switch to another set (keeping edits to the current one).
    pub fn switch_set(&mut self, name: &str) {
        self.store_active();
        if let Some(s) = self.macro_sets.iter().find(|s| s.name == name) {
            self.macros = s.macros.clone();
            self.active_set = name.to_string();
        }
    }

    pub fn set_names(&self) -> Vec<String> {
        self.macro_sets.iter().map(|s| s.name.clone()).collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Digital {
    pub enabled: bool,
    pub udp_port: u16,
    /// Log QSOs that WSJT-X/JTDX report as logged.
    pub auto_log: bool,
    /// Also join a WSJT-X/JTDX multicast group (shared with GridTracker). Empty = off.
    pub multicast_group: String,
    pub multicast_port: u16,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ThemeChoice {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeChoice,
    /// Extra zoom on top of the display's own scaling (1.0 = 100%).
    pub zoom: f32,
    pub show_cw: bool,
    pub show_digital: bool,
    pub show_worked: bool,
    pub show_log: bool,
    /// CW decoder panel (decodes the radio's I/Q stream over TCI, receive only).
    pub show_cw_decoder: bool,
    /// What the CW decoder does with text it decoded while we were transmitting.
    pub cw_decoder_own: OwnText,
    /// The CW decoder guesses dits and dahs lost in a fade (shown in their own colour).
    pub cw_decoder_guess: bool,
    /// The CW decoder corrects garbled words from where they stand in an over (GQ KQ DE
    /// at the start of an over is CQ CQ DE); corrected words are shown in their own colour.
    pub cw_decoder_correct: bool,
    /// Which decoder's reading the CW decoder panel shows.
    pub cw_decoder_reading: CwReading,
    /// Hand-sent spacing: a word gap inside a known word or call may be a slow sender's
    /// stray pause (neural and combined readings).
    pub cw_decoder_hand_sent: bool,
    /// Neural reading: letters the network was less sure of than this are shown as guesses.
    pub cw_decoder_dim: f32,
    /// Receiver the CW decoder listens to (TCI trx: 0 = RX1).
    pub cw_decoder_rx: u32,
    /// SSTV window open (receives pictures from the radio's audio over TCI).
    pub show_sstv: bool,
    /// SSTV mode to decode in (short name, e.g. "S1"); empty: from the VIS header.
    pub sstv_mode: String,
    /// Smooth noise out of received SSTV pictures (the Smoothing slider starts at auto;
    /// off: pictures are kept as received and the slider starts at off).
    pub sstv_smoothing: bool,
    /// Pause the CW decoder while an SSTV picture or WeFax chart comes in (saves CPU).
    pub sstv_pause_cw: bool,
    /// Receiver whose audio SSTV/WeFax decodes (TCI trx: 0 = RX1).
    pub sstv_rx: u32,
    /// SSTV sending: mode (short name), text lines under the picture (macros work), and
    /// whether the station callsign goes on top.
    pub sstv_tx_mode: String,
    pub sstv_tx_text: String,
    pub sstv_tx_call: bool,
    /// SSTV window's place and size when last open: x, y, width, height in points.
    pub sstv_window: Option<[f32; 4]>,
    /// Font for the interface (monospace text keeps its own font).
    pub font: FontChoice,
    /// Points added to every text size (default -1: one point smaller than the original design).
    pub font_size_delta: f32,
}

/// The CW decoder's reading: the classic decoder, the neural network, or both letter by
/// letter.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum CwReading {
    Classic,
    Neural,
    Combined,
}

impl CwReading {
    pub fn mode(self) -> cwdecode::decoder::Mode {
        use cwdecode::decoder::Mode;
        match self {
            CwReading::Classic => Mode::Classic,
            CwReading::Neural => Mode::Neural,
            CwReading::Combined => Mode::Fused,
        }
    }
}

/// The CW decoder's copy of our own sending.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum OwnText {
    /// Shown in its own colour.
    Colour,
    /// Left out (a space where it was).
    Hide,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum FontChoice {
    /// egui's built-in font (the original look).
    Standard,
    /// The system interface font (San Francisco on macOS, Segoe UI on Windows).
    System,
    /// Arial Narrow (macOS; on Windows it comes with Office).
    Narrow,
    /// Avenir Next Condensed on macOS, Bahnschrift on Windows.
    Compact,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            station: Station::default(),
            radio: Radio::default(),
            lookups: lookup::Credentials::default(),
            digital: Digital::default(),
            database: Database::default(),
            uploads: Uploads::default(),
            contest: Contest::default(),
            appearance: Appearance::default(),
        }
    }
}

impl Default for Station {
    fn default() -> Self {
        Station {
            callsign: String::new(),
            operator: String::new(),
            grid: String::new(),
            name: String::new(),
            qth: String::new(),
            rig: String::new(),
            antenna: String::new(),
            power_w: 100.0,
        }
    }
}

/// The default macro set, in Log4OM's macro file format (`text###label`).
const DEFAULT_MACROS: &str = "CQ CQ CQ DE * * * PSE K###CQ
* *###MYCALL
!?###
! DE * UR RST <STTXF> <STTX> <STTX> OP IS <MY_NAME> <MY_NAME>  ! DE * (###QSO
! DE * DR OM TU FER QSO HPE CUAGN 73 ES GL  ! DE * TU|SK| E E###73
QRZ?###
AGN###
! DE *###
! 5NN###
! UR <STTX> TU###
UR <STTX>###
TU###";

/// Parse a Log4OM macro file (`text###label` per line) into QuickLog macros.
pub fn parse_l4o_macros(t: &str) -> Vec<Macro> {
    t.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| {
            let (text, label) = l.split_once("###")?;
            (!text.trim().is_empty()).then(|| Macro { label: label.trim().to_string(), text: translate_l4o_macro(text.trim()) })
        })
        .collect()
}

impl Default for Radio {
    fn default() -> Self {
        Radio {
            tci_enabled: true,
            tci_address: "127.0.0.1:40001".into(),
            cw_speed_wpm: 25,
            call_from_spot_click: true,
            macros: parse_l4o_macros(DEFAULT_MACROS),
            // Left empty here so that older settings files (which have `macros` only) keep their
            // own macros as "Default": `ensure_sets` builds the sets after loading.
            macro_sets: Vec::new(),
            active_set: String::new(),
        }
    }
}

impl Default for Digital {
    fn default() -> Self {
        Digital { enabled: true, udp_port: 2237, auto_log: true, multicast_group: String::new(), multicast_port: 2237 }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Appearance {
            theme: ThemeChoice::System,
            zoom: 1.0,
            show_cw: true,
            show_digital: true,
            show_worked: true,
            show_log: true,
            show_cw_decoder: false,
            cw_decoder_own: OwnText::Colour,
            // Off: on the SDRainer recordings it made the copy slightly worse.
            cw_decoder_guess: false,
            cw_decoder_correct: true,
            cw_decoder_reading: CwReading::Combined,
            cw_decoder_hand_sent: false,
            cw_decoder_dim: 0.5,
            cw_decoder_rx: 0,
            show_sstv: false,
            sstv_mode: String::new(),
            sstv_smoothing: true,
            sstv_pause_cw: true,
            sstv_rx: 0,
            sstv_tx_mode: "M1".into(),
            sstv_tx_text: "{CALL} UR {RS}\nTNX QSO 73".into(),
            sstv_tx_call: true,
            sstv_window: None,
            font: FontChoice::Standard,
            font_size_delta: -1.0,
        }
    }
}

pub fn data_dir() -> PathBuf {
    // QUICKLOG_DATA points a test run at a separate folder.
    if let Some(d) = std::env::var_os("QUICKLOG_DATA") {
        return PathBuf::from(d);
    }
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("QuickLog")
}

impl Settings {
    pub fn path() -> PathBuf {
        data_dir().join("settings.json")
    }

    /// Load settings; on first run seed them from Log4OM's configuration if present.
    pub fn load() -> (Settings, Option<String>) {
        let (mut s, note) = Self::load_raw();
        s.radio.ensure_sets();
        (s, note)
    }

    fn load_raw() -> (Settings, Option<String>) {
        if let Ok(t) = std::fs::read_to_string(Self::path()) {
            if let Ok(s) = serde_json::from_str(&t) {
                return (s, None);
            }
        }
        let l4o = l4o_import::default_log4om_config();
        match from_log4om(&l4o) {
            Some(mut s) => {
                s.radio.ensure_sets();
                let _ = s.save();
                (s, Some("Settings imported from Log4OM".into()))
            }
            None => (Settings::default(), None),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        let tmp = p.with_extension("tmp");
        // Save the working macros into their set too.
        let mut s = self.clone();
        s.radio.store_active();
        std::fs::write(&tmp, serde_json::to_string_pretty(&s).unwrap())?;
        std::fs::rename(tmp, p)
    }
}

/// Translate Log4OM macro tokens: `*` my call, `!` his call, `<NAME>`, `<STTX>` ...
fn translate_l4o_macro(t: &str) -> String {
    t.replace('*', "{MYCALL}")
        .replace('!', "{CALL}")
        .replace("<STTXF>", "{RST}")
        .replace("<STTX>", "{RSTC}")
        .replace("<NAME>", "{NAME}")
        .replace("<MY_QTH>", "{MYQTH}")
        .replace("<MY_NAME>", "{MYNAME}")
}

/// Upload settings from Log4OM's config (read-only), uploads off.
pub fn uploads_from_log4om() -> Option<Uploads> {
    Some(from_log4om(&l4o_import::default_log4om_config())?.uploads)
}

/// Database settings from Log4OM's config (read-only), writes off.
pub fn database_from_log4om() -> Option<Database> {
    Some(from_log4om(&l4o_import::default_log4om_config())?.database)
}

/// Re-read CW macros from Log4OM's current macro file (read-only).
pub fn macros_from_log4om() -> Option<Vec<Macro>> {
    let s = from_log4om(&l4o_import::default_log4om_config())?;
    Some(s.radio.macros)
}

/// Seed settings from Log4OM's config.json (read-only).
fn from_log4om(path: &Path) -> Option<Settings> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let running = v["RunningConfigurationId"].as_str().unwrap_or("");
    let profiles = v["UserConfigs"].as_array()?;
    let p = profiles.iter().find(|p| p["ConfigurationId"].as_str() == Some(running)).or(profiles.first())?;
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    let mut st = Settings::default();
    st.station = Station {
        callsign: s("StationCallsign"),
        operator: s("Operator"),
        grid: s("StationLocator"),
        name: s("MyName"),
        qth: s("MyCity"),
        rig: s("MyRig"),
        antenna: s("MyAntenna"),
        power_w: p["TxPower"].as_f64().unwrap_or(100.0),
    };
    st.lookups = lookup::Credentials {
        qrz_user: s("QRZCOMUser"),
        qrz_password: s("QRZCOMPassword"),
        hamqth_user: s("HAMQTHUser"),
        hamqth_password: s("HAMQTHPassword"),
    };
    // Upload credentials (uploads stay off until switched on here).
    st.uploads.qrz_api_key = s("QRZCOMApiKey");
    if !s("LOTWExecutablePath").is_empty() {
        st.uploads.tqsl_path = s("LOTWExecutablePath");
    }
    st.uploads.lotw_station = s("LOTWStationId");
    st.uploads.tqsl_password = s("LOTWTQSLPassword");
    // Shared log database: read-only until the user allows writes.
    if let Ok(src) = l4o_import::source_from_log4om_config(path) {
        st.database = Database {
            server_enabled: true,
            host: src.host,
            port: src.port,
            user: src.user,
            password: src.password,
            name: src.database,
            ..Database::default()
        };
    }
    // TCI driver = CATSoftware 30
    if let Some(drv) = p["CATConfiguration"]["CATDrivers"].as_array().and_then(|d| d.iter().find(|d| d["CATSoftware"].as_i64() == Some(30))) {
        let addr = drv["RadioNetworkAddress"].as_str().unwrap_or("127.0.0.1");
        let port = drv["RadioNetworkPort"].as_u64().unwrap_or(40001);
        st.radio.tci_address = format!("{addr}:{port}");
    }
    if let Some(w) = p["KeyerCurrentSpeed"].as_u64() {
        st.radio.cw_speed_wpm = w as u32;
    }
    if let Some(mf) = p["KeyerLastMacroFile"].as_str() {
        if let Ok(t) = std::fs::read_to_string(mf) {
            let macros = parse_l4o_macros(&t);
            if !macros.is_empty() {
                st.radio.macros = macros;
            }
        }
    }
    // WSJT-X/GridTracker UDP connection
    if let Some(c) = p["Connections"].as_array().and_then(|c| c.iter().find(|c| c["NetworkInboundMessageType"].as_i64() == Some(3))) {
        if let Some(port) = c["SourcePort"].as_u64() {
            st.digital.udp_port = port as u16;
        }
    }
    Some(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn macro_tokens() {
        assert_eq!(translate_l4o_macro("! DE * YR RST <STTXF> <STTX> NAME IS <NAME>"), "{CALL} DE {MYCALL} YR RST {RST} {RSTC} NAME IS {NAME}");
    }

    #[test]
    fn macro_sets_migrate_and_switch() {
        // An older settings file with only `macros`: they become the Default set.
        let mut s: Settings = serde_json::from_str(r#"{"radio":{"macros":[{"label":"X","text":"MINE"}]}}"#).unwrap();
        s.radio.ensure_sets();
        assert_eq!(s.radio.set_names(), ["Default", "Contest", "POTA"]);
        assert_eq!(s.radio.active_set, "Default");
        assert_eq!(s.radio.macros[0].text, "MINE");
        // Edit, switch away and back: the edit is kept.
        s.radio.macros[0].text = "EDITED".into();
        s.radio.switch_set("Contest");
        assert!(s.radio.macros[0].text.starts_with("CQ TEST"));
        s.radio.switch_set("Default");
        assert_eq!(s.radio.macros[0].text, "EDITED");
        // A saved file round-trips its sets.
        let mut c = s.clone();
        c.radio.store_active();
        let back: Settings = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.radio.macro_sets.len(), 3);
        assert_eq!(back.radio.active_set, "Default");
    }

    #[test]
    fn default_macros() {
        let m = Radio::default().macros;
        assert_eq!(m.len(), 12);
        assert_eq!((m[0].label.as_str(), m[0].text.as_str()), ("CQ", "CQ CQ CQ DE {MYCALL} {MYCALL} {MYCALL} PSE K"));
        assert_eq!((m[2].label.as_str(), m[2].text.as_str()), ("", "{CALL}?"));
        assert!(m.iter().all(|x| !x.text.contains('\r')));
    }
}

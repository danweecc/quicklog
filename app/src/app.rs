//! Application state and the per-frame update loop.

use crate::settings::{data_dir, Settings};
use crate::{theme, ui};
use chrono::{NaiveDateTime, Utc};
use crossbeam_channel::{unbounded, Receiver};
use logcore::country::{CountryDb, Entity};
use logcore::worked::{Need, WorkedIndex};
use logcore::{band, Qso, Store};
use lookup::{CallInfo, LookupService, Reply};
use radio::tci::{Command, TciClient};
use radio::RadioState;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// QSOs within this many days count as "this contest" (contests last at most 48 h).
pub const CONTEST_DAYS: i64 = 4;

/// Everything loaded off the UI thread at startup.
pub struct Loaded {
    pub store: Store,
    pub log: Vec<Qso>,
    pub worked: WorkedIndex,
    pub cty: CountryDb,
    pub took: Duration,
    pub restored: Option<std::path::PathBuf>,
}

pub enum Job {
    Loaded(anyhow::Result<Loaded>),
    Imported(anyhow::Result<(usize, usize)>),
    CtyUpdated(anyhow::Result<CountryDb>),
    ScpUpdated(crate::scp::Scp),
}

#[derive(Default)]
pub struct Entry {
    pub call: String,
    /// Nickname for macros ({OM}); not logged. Filled from the looked-up first name
    /// unless the operator typed one.
    pub nick: String,
    pub auto_nick: String,
    pub rst_sent: String,
    pub rst_rcvd: String,
    pub name: String,
    pub qth: String,
    pub grid: String,
    pub comment: String,
    /// Contest: received serial number and received exchange.
    pub srx: String,
    pub srx_string: String,
    pub band: String,
    pub mode: String,
    /// Transmit frequency (logged as FREQ).
    pub freq_khz: String,
    /// Receive frequency when working split (logged as FREQ_RX); empty otherwise.
    pub freq_rx_khz: String,
    /// band/mode/freq follow the radio until the operator edits them.
    pub manual: bool,
    pub start: Option<NaiveDateTime>,
    pub last_edit: Option<Instant>,
    pub looked_up: String,
    pub info: Option<CallInfo>,
    pub lookup_note: String,
    pub entity: Option<Entity>,
    pub focus_call: bool,
    /// Values filled in automatically (lookup / previous QSOs); replaced when the call
    /// changes, unless the operator has edited them.
    /// "Lock time": QSO time frozen at the moment the box was ticked. Cleared on save,
    /// when the call is cleared, when the QSO is cleared, or if the call stops being valid.
    pub locked_time: Option<NaiveDateTime>,
    pub auto_name: String,
    /// Zone pre-filled into the received contest exchange.
    pub auto_srx: String,
    pub auto_qth: String,
    pub auto_grid: String,
}

impl Entry {
    /// Nickname from the first word of the (auto-filled) name, only when the operator
    /// hasn't typed their own.
    pub fn fill_auto_nick(&mut self) {
        let n = self.name.split_whitespace().next().unwrap_or("").to_string();
        if !n.is_empty() && (self.nick.is_empty() || self.nick == self.auto_nick) {
            self.nick = n.clone();
            self.auto_nick = n;
        }
    }
}


#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    Station,
    RadioCw,
    Lookups,
    Digital,
    Database,
    Uploads,
    Appearance,
}

pub struct App {
    pub settings: Settings,
    pub draft: Option<(Settings, SettingsPage)>,
    pub store: Option<Store>,
    pub log: Vec<Qso>,
    pub worked: WorkedIndex,
    pub cty: CountryDb,
    pub scp: crate::scp::Scp,
    scp_checked: bool,
    /// (contest mode, contest id) the logbook filter was built for.
    filter_contest: (bool, String),
    pub jobs: Receiver<Job>,
    pub job_tx: crossbeam_channel::Sender<Job>,
    pub busy: Option<String>,
    pub tci: Option<TciClient>,
    pub radio: RadioState,
    /// CW decoder on the radio's I/Q stream (while its panel is shown and the radio is up).
    pub cwrx: Option<crate::cwrx::CwRx>,
    cwrx_radio: (u64, u64),
    /// The receiver the CW decoder's I/Q stream comes from (TCI trx).
    cwrx_rx: u32,
    /// SSTV receiver (while its window is open).
    pub sstv: Option<crate::sstv::SstvRx>,
    /// The TCI link and receiver the SSTV receiver gets audio from (address of its state).
    sstv_tci: (usize, u32),
    pub sstv_ui: crate::ui::sstv::State,
    pub sync: Option<crate::sync::SyncHandle>,
    pub uploads: Option<crate::uploads::UploadHandle>,
    pub upload_status: String,
    pub upload_test: Arc<std::sync::Mutex<Option<String>>>,
    /// Last keyboard/mouse activity or QSO (for "upload when idle").
    pub last_activity: Instant,
    pub idle_upload_done: bool,
    /// When a working radio link was lost (cleared on reconnect).
    pub radio_lost_at: Option<Instant>,
    /// Frequency just requested by scroll-tuning (shown until the radio confirms it).
    pub tune_target: Option<(u64, Instant)>,
    /// The shared server log can't be reached; working from the local copy.
    pub server_offline: bool,
    pub sync_status: String,
    pub db_test: Arc<std::sync::Mutex<Option<String>>>,
    pub wsjtx: Option<wsjtx::Listener>,
    /// Second listener on the WSJT-X/JTDX multicast group (optional).
    pub wsjtx_multi: Option<wsjtx::Listener>,
    pub wsjtx_error: Option<String>,
    pub wsjtx_status: Option<wsjtx::Status>,
    /// Digital programs heard from (JTDX, WSJT-X, ...): name -> last time heard.
    pub digital_clients: std::collections::BTreeMap<String, Instant>,
    pub lookup: LookupService,
    pub entry: Entry,
    pub cw_text: String,
    /// "Type CW" pop-up is open; lines sent from it (newest last).
    pub cw_window: bool,
    pub cw_window_focus: bool,
    pub cw_sent_lines: Vec<String>,
    pub filter: String,
    pub filtered: Vec<usize>,
    pub filter_dirty: bool,
    pub selected: Option<i64>,
    pub editing: Option<(Qso, String)>,
    /// The Help > About window is open.
    pub show_about: bool,
    /// The QSO as it was when the edit window opened (to spot a changed call and
    /// which details still belong to the old call).
    pub edit_orig: Option<Qso>,
    pub confirm_delete: Option<i64>,
    pub toasts: Vec<(String, Instant)>,
    pub started: Instant,
    pub ready_in: Option<Duration>,
    pub ctx: egui::Context,
    /// Developer screenshot support (QUICKLOG_SHOT=file.png).
    pub shot_frames: u32,
    /// The window has been checked against the screen size (once, at startup).
    fit_checked: bool,
    /// Screen scale the window's largest size was last set for (see `cap_window_size`).
    capped_for_ppp: f32,
    /// Largest window side, in points at the main window's scale, the GPU can draw (0: not known yet).
    pub max_window_pts: f32,
    /// The main window was asked to close: QuickLog is shutting down (and that is in the journal).
    pub closing: bool,
    /// The SSTV window was open when the main window was asked to close. Windows may close it
    /// as part of shutting down; it should still open next time.
    sstv_open_at_close: bool,
}

fn notifier(ctx: &egui::Context) -> Arc<dyn Fn() + Send + Sync> {
    let c = ctx.clone();
    Arc::new(move || c.request_repaint())
}

pub fn cty_path() -> std::path::PathBuf {
    data_dir().join("refdata").join("cty_wt_mod.dat")
}

fn load_everything() -> anyhow::Result<Loaded> {
    let t = Instant::now();
    let dir = data_dir();
    std::fs::create_dir_all(dir.join("refdata"))?;
    let cty_thread = std::thread::spawn(|| {
        let p = cty_path();
        if !p.exists() {
            seed_cty_from_log4om(&p);
        }
        CountryDb::parse(&std::fs::read_to_string(&p).unwrap_or_default())
    });
    let path = dir.join("log.sqlite");
    let mut restored = None;
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    // Never silently start with an empty log when a backup exists.
    if size == 0 {
        if let Some(b) = newest_backup() {
            std::fs::copy(&b, &path)?;
            restored = Some(b);
        }
    }
    let mut store = Store::open(&path)?;
    if store.count()? == 0 && restored.is_none() {
        if let Some(b) = newest_backup() {
            drop(store);
            for ext in ["sqlite-wal", "sqlite-shm"] {
                let _ = std::fs::remove_file(path.with_extension(ext));
            }
            let empty = path.with_extension(format!("empty-{}.sqlite", Utc::now().format("%Y%m%d-%H%M%S")));
            std::fs::rename(&path, &empty)?;
            std::fs::copy(&b, &path)?;
            restored = Some(b);
            store = Store::open(&path)?;
        }
    }
    let log = store.load_all()?;
    journal(&format!("opened {} ({} bytes on disk), {} QSOs{}", path.display(), size, log.len(), restored.as_ref().map(|b| format!(", restored from {}", b.display())).unwrap_or_default()));
    let worked = WorkedIndex::build(&log);
    let cty = cty_thread.join().unwrap_or_default();
    Ok(Loaded { store, log, worked, cty, took: t.elapsed(), restored })
}

pub fn backup_dir() -> std::path::PathBuf {
    data_dir().join("backups")
}

fn newest_backup() -> Option<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(backup_dir())
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().map(|x| x == "sqlite").unwrap_or(false))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    v.sort();
    // Newest backup that actually contains QSOs.
    v.into_iter().rev().map(|(_, p)| p).find(|p| {
        rusqlite_count(p).map(|n| n > 0).unwrap_or(false)
    })
}

fn rusqlite_count(p: &std::path::Path) -> Option<i64> {
    // Open a scratch copy so a backup file is never modified by the check.
    let tmp = std::env::temp_dir().join("quicklog-backup-check.sqlite");
    std::fs::copy(p, &tmp).ok()?;
    let n = Store::open(&tmp).ok()?.count().ok();
    let _ = std::fs::remove_file(&tmp);
    n
}

/// Append a line to QuickLog's own activity log (data dir/quicklog.log).
pub fn journal(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("quicklog.log")) {
        let _ = writeln!(f, "{} {}", Utc::now().format("%Y-%m-%d %H:%M:%S"), line);
    }
}

/// Keep a daily snapshot of the log (last 10 kept). Runs in the background.
fn backup_in_background(n: usize) {
    if n == 0 {
        return;
    }
    std::thread::spawn(move || {
        let dir = backup_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        // Clear leftovers of a backup interrupted by closing the app.
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".partial") || name.ends_with("-journal") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let dest = dir.join(format!("log-{}.sqlite", Utc::now().format("%Y%m%d")));
        if dest.exists() {
            return;
        }
        // Write under a temporary name and rename only when complete.
        let partial = dest.with_extension("partial");
        match Store::open(data_dir().join("log.sqlite")).and_then(|s| s.backup_to(&partial)) {
            Ok(()) => match std::fs::rename(&partial, &dest) {
                Ok(()) => journal(&format!("backup written: {} ({n} QSOs)", dest.display())),
                Err(e) => journal(&format!("backup rename failed: {e}")),
            },
            Err(e) => journal(&format!("backup failed: {e}")),
        }
        let mut all: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().map(|e| e == "sqlite").unwrap_or(false)).collect();
        all.sort();
        while all.len() > 10 {
            let _ = std::fs::remove_file(all.remove(0));
        }
    });
}

/// First run: borrow the newest cty_wt_mod file Log4OM already downloaded.
fn seed_cty_from_log4om(dest: &std::path::Path) {
    let dir = dirs::config_dir().unwrap_or_default().join("Log4OM2").join("temp");
    let newest = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("cty_wt_mod"))
        .max_by_key(|e| e.file_name());
    if let Some(f) = newest {
        let _ = std::fs::copy(f.path(), dest);
    }
}

fn download_cty() -> anyhow::Result<CountryDb> {
    let text = ureq::get("https://www.country-files.com/cty/cty_wt_mod.dat")
        .call()?
        .body_mut()
        .read_to_string()?;
    let db = CountryDb::parse(&text);
    anyhow::ensure!(db.len() > 300, "downloaded country file looks incomplete");
    let p = cty_path();
    std::fs::write(p.with_extension("tmp"), &text)?;
    std::fs::rename(p.with_extension("tmp"), &p)?;
    Ok(db)
}

impl App {
    pub fn new(cc: &eframe::CreationContext, started: Instant) -> App {
        let ctx = cc.egui_ctx.clone();
        theme::install(&ctx);
        let (settings, note) = Settings::load();
        theme::apply(&ctx, &settings.appearance);
        let (job_tx, jobs) = unbounded();
        {
            let tx = job_tx.clone();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Job::Loaded(load_everything()));
                c.request_repaint();
            });
        }
        let lookup = LookupService::start(settings.lookups.clone(), data_dir().join("lookup_cache.json"), notifier(&ctx));
        let mut app = App {
            settings,
            draft: None,
            store: None,
            log: vec![],
            worked: WorkedIndex::default(),
            cty: CountryDb::default(),
            scp: crate::scp::Scp::load(),
            scp_checked: false,
            filter_contest: (false, String::new()),
            jobs,
            job_tx,
            busy: Some("Opening log...".into()),
            tci: None,
            cwrx: None,
            cwrx_radio: (0, 0),
            cwrx_rx: 0,
            sstv: None,
            sstv_tci: (0, 0),
            sstv_ui: Default::default(),
            radio: RadioState::default(),
            sync: None,
            radio_lost_at: None,
            tune_target: None,
            server_offline: false,
            uploads: None,
            upload_status: String::new(),
            upload_test: Arc::new(std::sync::Mutex::new(None)),
            last_activity: Instant::now(),
            idle_upload_done: false,
            sync_status: String::new(),
            db_test: Arc::new(std::sync::Mutex::new(None)),
            wsjtx: None,
            wsjtx_multi: None,
            wsjtx_error: None,
            wsjtx_status: None,
            digital_clients: Default::default(),
            lookup,
            entry: Entry { focus_call: true, ..Default::default() },
            cw_text: String::new(),
            cw_window: false,
            cw_window_focus: false,
            cw_sent_lines: vec![],
            filter: String::new(),
            filtered: vec![],
            filter_dirty: true,
            selected: None,
            editing: None,
            show_about: false,
            edit_orig: None,
            confirm_delete: None,
            toasts: vec![],
            started,
            ready_in: None,
            ctx: ctx.clone(),
            shot_frames: 0,
            fit_checked: false,
            capped_for_ppp: 0.0,
            max_window_pts: 0.0,
            closing: false,
            sstv_open_at_close: false,
        };
        if let Some(n) = note {
            app.toast(n);
        }
        app.start_services();
        app.reset_entry_defaults();
        app
    }

    /// (Re)start radio and WSJT-X links from settings.
    pub fn start_services(&mut self) {
        self.cwrx = None;
        self.tci = None;
        if self.settings.radio.tci_enabled {
            // The radio's own CW speed is adopted once connected; nothing is pushed on connect.
            self.tci = Some(TciClient::start(&self.settings.radio.tci_address, notifier(&self.ctx)));
        } else {
            self.radio = RadioState { status: "Radio link off".into(), ..Default::default() };
        }
        self.restart_sync();
        self.restart_uploads();
        self.wsjtx = None;
        self.wsjtx_error = None;
        self.wsjtx_multi = None;
        if self.settings.digital.enabled {
            let group = self.settings.digital.multicast_group.trim().parse::<std::net::Ipv4Addr>().ok();
            // Multicast on the same port as the main listener: one socket that also joins the group
            // (two sockets on one port only work on macOS if both share it).
            let same_port = group.is_some() && self.settings.digital.multicast_port == self.settings.digital.udp_port;
            match wsjtx::Listener::start_with(self.settings.digital.udp_port, if same_port { group } else { None }, notifier(&self.ctx)) {
                Ok(l) => self.wsjtx = Some(l),
                Err(e) => self.wsjtx_error = Some(format!("UDP port {} unavailable: {e}", self.settings.digital.udp_port)),
            }
            // Optional multicast group on its own port (shared with GridTracker).
            if let Some(group) = group.filter(|_| !same_port) {
                match wsjtx::Listener::start_with(self.settings.digital.multicast_port, Some(group), notifier(&self.ctx)) {
                    Ok(l) => self.wsjtx_multi = Some(l),
                    Err(e) => journal(&format!("multicast {group}:{} unavailable: {e}", self.settings.digital.multicast_port)),
                }
            }
        }
    }

    pub fn restart_sync(&mut self) {
        let db = self.settings.database.clone();
        if db.server_enabled && !db.host.is_empty() {
            match &self.sync {
                Some(s) => s.send(crate::sync::Cmd::Configure(db)),
                None => self.sync = Some(crate::sync::SyncHandle::start(db, notifier(&self.ctx))),
            }
            self.sync_status = if self.settings.database.allow_writes {
                "Server log: connecting...".into()
            } else {
                "Server log (read-only): connecting...".into()
            };
        } else {
            self.sync = None;
            self.sync_status = "Log on this PC only".into();
        }
    }

    pub fn restart_uploads(&mut self) {
        let u = self.settings.uploads.clone();
        if u.qrz_enabled || u.lotw_enabled {
            match &self.uploads {
                Some(h) => h.send(crate::uploads::Cmd::Configure(u)),
                None => self.uploads = Some(crate::uploads::UploadHandle::start(u, notifier(&self.ctx))),
            }
            self.upload_status = "Uploads on".into();
        } else {
            self.uploads = None;
            self.upload_status = String::new();
        }
    }

    pub fn upload_now(&mut self) {
        if let Some(h) = &self.uploads {
            h.send(crate::uploads::Cmd::Now);
        }
    }

    fn poll_uploads(&mut self, ctx: &egui::Context) {
        // Activity tracking for "upload when idle".
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_activity = Instant::now();
            self.idle_upload_done = false;
        }
        let u = &self.settings.uploads;
        if u.when_idle && !self.idle_upload_done && !self.radio.ptt && self.last_activity.elapsed() > Duration::from_secs(u.idle_minutes.max(1) as u64 * 60) {
            self.idle_upload_done = true;
            self.upload_now();
        }
        let Some(h) = &self.uploads else { return };
        let events: Vec<crate::uploads::Event> = h.events.try_iter().collect();
        for e in events {
            match e {
                crate::uploads::Event::Status(s) => self.upload_status = s,
                crate::uploads::Event::Changed { log, worked, summary } => {
                    self.log = log;
                    self.worked = worked;
                    self.filter_dirty = true;
                    self.upload_status = summary;
                    if let Some(s) = &self.sync {
                        s.send(crate::sync::Cmd::Now);
                    }
                }
            }
        }
    }

    fn poll_sync(&mut self) {
        let Some(s) = &self.sync else { return };
        let events: Vec<crate::sync::Event> = s.events.try_iter().collect();
        for e in events {
            match e {
                crate::sync::Event::Status(m) => {
                    if self.server_offline && !m.contains("fetching") {
                        self.toast("Server log is back");
                    }
                    self.server_offline = false;
                    self.sync_status = m;
                }
                crate::sync::Event::Error(m) => {
                    if !self.server_offline {
                        self.toast("Server log unreachable: working locally, changes will be sent when it's back");
                    }
                    self.server_offline = true;
                    self.sync_status = format!("{m} | retrying every 30 s");
                }
                crate::sync::Event::Changed { log, worked, summary } => {
                    if self.server_offline {
                        self.toast("Server log is back");
                    }
                    self.server_offline = false;
                    self.log = log;
                    self.worked = worked;
                    self.filter_dirty = true;
                    self.sync_status = summary;
                }
            }
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toasts.push((msg.into(), Instant::now()));
    }

    pub fn now_utc() -> NaiveDateTime {
        Utc::now().naive_utc().with_nanosecond_zero()
    }

    fn reset_entry_defaults(&mut self) {
        let e = &mut self.entry;
        // Band only ever comes from the frequency.
        if e.band.is_empty() {
            e.band = e.freq_khz.trim().parse::<f64>().ok().and_then(logcore::band::band_for_khz).unwrap_or("").into();
        }
        if e.mode.is_empty() {
            e.mode = "CW".into();
        }
    }

    pub fn default_rst(mode: &str) -> &'static str {
        // Voice: RS (59). CW and keyboard digital modes: RST (599).
        // WSJT-style modes report SNR in dB.
        match mode.to_ascii_uppercase().as_str() {
            "FT8" | "FT4" | "JT65" | "JT9" | "Q65" | "FST4" | "MSK144" => "-10",
            _ => match logcore::model::ModeClass::of(mode) {
                logcore::model::ModeClass::Phone => "59",
                _ => "599",
            },
        }
    }

    /// Fit a report to the mode: voice keeps two digits (599 -> 59), CW/RTTY add a tone digit (59 -> 599).
    pub fn fit_report(mode: &str, r: &str) -> String {
        let r = r.trim();
        if r.is_empty() {
            return Self::default_rst(mode).to_string();
        }
        let digits = r.chars().all(|c| c.is_ascii_digit());
        match (Self::default_rst(mode).len(), digits, r.len()) {
            (2, true, 3) => r[..2].to_string(),
            (3, true, 2) if !r.starts_with('-') => format!("{r}9"),
            _ => r.to_string(),
        }
    }

    pub fn clear_entry(&mut self) {
        let keep = (self.entry.band.clone(), self.entry.mode.clone(), self.entry.freq_khz.clone());
        self.entry = Entry { band: keep.0, mode: keep.1, freq_khz: keep.2, focus_call: true, ..Default::default() };
    }

    /// Called when the call field changes.
    pub fn on_call_changed(&mut self) {
        let call = self.entry.call.trim().to_ascii_uppercase();
        self.entry.last_edit = Some(Instant::now());
        if call.is_empty() {
            // Call cleared: start the QSO over (band/mode/frequency stay).
            self.clear_entry();
            return;
        }
        // Any change to the call releases a locked QSO time.
        self.entry.locked_time = None;
        // A different call: drop what was filled in for the previous one so the
        // new lookup can replace it. Anything the operator typed is kept.
        if self.entry.looked_up != call {
            let e = &mut self.entry;
            for (field, auto) in [(&mut e.name, &mut e.auto_name), (&mut e.qth, &mut e.auto_qth), (&mut e.grid, &mut e.auto_grid)] {
                if !auto.is_empty() && *field == *auto {
                    field.clear();
                }
                auto.clear();
            }
            if !e.auto_nick.is_empty() && e.nick == e.auto_nick {
                e.nick.clear();
            }
            e.auto_nick.clear();
            e.lookup_note.clear();
            e.looked_up.clear();
        }
        if self.entry.start.is_none() {
            self.entry.start = Some(Self::now_utc());
        }
        self.entry.entity = self.cty.lookup(&call);
        // Zone contests: pre-fill the received exchange with their zone (editable).
        if self.settings.contest.enabled {
            let e = self.entry.entity.clone();
            if let Some(z) = crate::contests::rcvd_zone(&self.settings.contest.contest_id, e.as_ref().map(|x| x.dxcc)) {
                let zone = e.map(|x| match z {
                    crate::contests::Zone::Cq => format!("{:02}", x.cqz),
                    crate::contests::Zone::Itu => format!("{:02}", x.ituz),
                });
                if self.entry.srx_string.is_empty() || self.entry.srx_string == self.entry.auto_srx {
                    self.entry.srx_string = zone.clone().unwrap_or_default();
                    self.entry.auto_srx = zone.unwrap_or_default();
                }
            }
        }
        if self.entry.info.as_ref().map(|i| i.call != call).unwrap_or(false) {
            self.entry.info = None;
        }
    }

    /// Already worked in the current contest on this band and mode (last 4 days).
    pub fn contest_dupe(&self) -> bool {
        let c = &self.settings.contest;
        let call = self.entry.call.trim();
        if !c.enabled || c.contest_id.trim().is_empty() || call.len() < 3 {
            return false;
        }
        let since = Self::now_utc() - chrono::Duration::days(CONTEST_DAYS);
        let class = logcore::model::ModeClass::of(&self.entry.mode);
        self.log
            .iter()
            .take_while(|q| q.start >= since)
            .any(|q| q.call == call && q.band == self.entry.band && q.mode_class() == class && q.extra.get("CONTEST_ID").map(|s| s.eq_ignore_ascii_case(c.contest_id.trim())).unwrap_or(false))
    }

    /// Switch contest: set the ID, serial use and our exchange from the preset, and
    /// continue the serial count if this contest already has QSOs in the last 4 days.
    pub fn choose_contest(&mut self, id: &str) {
        let since = Self::now_utc() - chrono::Duration::days(CONTEST_DAYS);
        let done = self.log.iter().take_while(|q| q.start >= since).filter(|q| q.extra.get("CONTEST_ID").map(|s| s.eq_ignore_ascii_case(id)).unwrap_or(false)).count() as u32;
        let st = &self.settings.station;
        let me = self.cty.lookup(&st.callsign);
        let c = &mut self.settings.contest;
        c.contest_id = id.to_string();
        c.next_serial = done + 1;
        if let Some(p) = crate::contests::find(id) {
            c.use_serial = p.serial;
            c.exchange = crate::contests::fill(p.sent, me.as_ref().map(|e| e.cqz), me.as_ref().map(|e| e.ituz), st.power_w, &st.name, &st.grid);
        }
        let _ = self.settings.save();
    }

    /// A callsign that resolves to a DXCC entity (needed before the time can be locked).
    pub fn call_is_valid(&self) -> bool {
        let c = self.entry.call.trim();
        c.len() >= 3 && c.chars().any(|ch| ch.is_ascii_digit()) && self.entry.entity.is_some()
    }

    pub fn need_for(&self, call: &str, entity: Option<&Entity>, band: &str, mode: &str) -> Need {
        self.worked.need(call, entity.map(|e| e.dxcc), band, mode)
    }

    pub fn build_qso(&self) -> Qso {
        let e = &self.entry;
        let st = &self.settings.station;
        let mut q = Qso {
            call: e.call.trim().to_ascii_uppercase(),
            // QSO time = the moment it is saved (UTC), unless locked earlier.
            start: e.locked_time.unwrap_or_else(Self::now_utc),
            end: None,
            band: e.band.clone(),
            mode: e.mode.clone(),
            freq_khz: e.freq_khz.trim().parse().ok(),
            freq_rx_khz: e.freq_rx_khz.trim().parse().ok(),
            rst_sent: Self::fit_report(&e.mode, &e.rst_sent),
            rst_rcvd: Self::fit_report(&e.mode, &e.rst_rcvd),
            name: e.name.trim().to_string(),
            qth: e.qth.trim().to_string(),
            grid: e.grid.trim().to_string(),
            comment: e.comment.trim().to_string(),
            station_call: st.callsign.clone(),
            operator: if st.operator.is_empty() { st.callsign.clone() } else { st.operator.clone() },
            my_grid: st.grid.clone(),
            tx_pwr: (st.power_w > 0.0).then_some(st.power_w),
            ..Default::default()
        };
        if !e.nick.trim().is_empty() {
            q.extra.insert(logcore::model::NICKNAME.into(), e.nick.trim().to_string());
        }
        if let Some(en) = &e.entity {
            q.country = en.name.clone();
            q.dxcc = Some(en.dxcc);
            q.cqz = Some(en.cqz);
            q.ituz = Some(en.ituz);
            q.cont = en.cont.clone();
        }
        if let Some(i) = &e.info {
            q.state = i.state.clone();
            // Extra details from the online lookup, stored under their ADIF names.
            for (k, v) in [("CNTY", &i.county), ("QSL_VIA", &i.qsl_via), ("EMAIL", &i.email)] {
                if !v.trim().is_empty() {
                    q.extra.insert(k.into(), v.trim().to_string());
                }
            }
        }
        // Contest fields, stored the way Log4OM / ADIF do.
        let c = &self.settings.contest;
        if c.enabled {
            if !c.contest_id.trim().is_empty() {
                q.extra.insert("CONTEST_ID".into(), c.contest_id.trim().to_string());
            }
            if c.use_serial {
                q.extra.insert("STX".into(), c.next_serial.to_string());
            }
            if !c.exchange.trim().is_empty() {
                q.extra.insert("STX_STRING".into(), c.exchange.trim().to_string());
            }
            if !e.srx.trim().is_empty() {
                q.extra.insert("SRX".into(), e.srx.trim().to_string());
            }
            if !e.srx_string.trim().is_empty() {
                q.extra.insert("SRX_STRING".into(), e.srx_string.trim().to_uppercase());
            }
        }
        if let Some(rx) = q.freq_rx_khz.and_then(band::band_for_khz) {
            if rx != q.band {
                q.extra.insert("BAND_RX".into(), rx.to_string());
            }
        }
        if !st.rig.is_empty() {
            q.extra.insert("MY_RIG".into(), st.rig.clone());
        }
        if !st.antenna.is_empty() {
            q.extra.insert("MY_ANTENNA".into(), st.antenna.clone());
        }
        for svc in ["QSL", "LOTW", "EQSL", "QRZCOM", "CLUBLOG"] {
            q.confirmation_mut(svc);
        }
        q
    }

    /// Save a QSO to the store and the in-memory views.
    pub fn add_qso(&mut self, mut q: Qso) -> bool {
        let Some(store) = self.store.as_mut() else {
            self.toast("Log is still opening; try again in a moment");
            return false;
        };
        match store.insert(&mut q) {
            Ok(_) => {
                self.worked.add(&q);
                self.toast(format!("Logged {} on {} {}", q.call, q.band, q.mode));
                self.log.insert(0, q);
                self.filter_dirty = true;
                if let Some(s) = &self.sync {
                    s.send(crate::sync::Cmd::Now);
                }
                if let Some(u) = &self.uploads {
                    u.send(crate::uploads::Cmd::Logged);
                }
                self.last_activity = Instant::now();
                true
            }
            Err(e) => {
                let msg = if e.to_string().contains("UNIQUE") { format!("{} is already in the log at that time", q.call) } else { e.to_string() };
                self.toast(msg);
                false
            }
        }
    }

    pub fn log_entry(&mut self) {
        if self.entry.call.trim().len() < 3 {
            return;
        }
        if self.entry.band.is_empty() {
            self.toast("Enter a frequency first: the band comes from it");
            return;
        }
        let q = self.build_qso();
        if self.add_qso(q) {
            let c = &mut self.settings.contest;
            if c.enabled && c.use_serial {
                c.next_serial += 1;
                let _ = self.settings.save();
            }
            self.clear_entry();
        }
    }

    pub fn save_edit(&mut self, q: Qso) {
        let Some(store) = self.store.as_mut() else { return };
        let res = if q.legacy_id.is_some() && self.settings.database.server_enabled { store.edit_server_qso(&q) } else { store.update(&q) };
        match res {
            Ok(()) => {
                if q.legacy_id.is_some() && self.settings.database.server_enabled {
                    if let Some(s) = &self.sync {
                        s.send(crate::sync::Cmd::Now);
                    }
                }
                if let Some(slot) = self.log.iter_mut().find(|x| x.id == q.id) {
                    *slot = q;
                }
                self.log.sort_by(|a, b| b.start.cmp(&a.start));
                self.worked.rebuild(&self.log);
                self.filter_dirty = true;
                self.toast("QSO updated");
            }
            Err(e) => self.toast(format!("Could not save: {e}")),
        }
    }

    pub fn delete_qso(&mut self, id: i64) {
        let Some(store) = self.store.as_mut() else { return };
        let server_id = self.log.iter().find(|q| q.id == Some(id)).and_then(|q| q.legacy_id);
        if let Err(e) = store.delete(id) {
            self.toast(format!("Could not delete: {e}"));
            return;
        }
        if let (Some(sid), true) = (server_id, self.settings.database.server_enabled) {
            let _ = store.queue_server_delete(sid);
            if let Some(s) = &self.sync {
                s.send(crate::sync::Cmd::Now);
            }
        }
        self.log.retain(|q| q.id != Some(id));
        self.worked.rebuild(&self.log);
        self.filter_dirty = true;
        self.toast("QSO deleted");
    }

    /// Expand macro variables. Both QuickLog's {VARS} and Log4OM's own tokens work,
    /// so macros can be pasted from Log4OM unchanged.
    pub fn expand_macro(&self, text: &str) -> String {
        let e = &self.entry;
        let st = &self.settings.station;
        // Cut numbers for CW: 9 -> N, 0 -> T (599 -> 5NN).
        let cut = |r: &str| r.replace('9', "N").replace('0', "T");
        let rst = if e.rst_sent.is_empty() { App::default_rst(&e.mode).to_string() } else { e.rst_sent.clone() };
        let rstr = if e.rst_rcvd.is_empty() { App::default_rst(&e.mode).to_string() } else { e.rst_rcvd.clone() };
        let first = |s: &str| s.split_whitespace().next().unwrap_or("").to_string();
        let op = if st.operator.is_empty() { st.callsign.clone() } else { st.operator.clone() };
        let country = e.entity.as_ref().map(|x| x.name.clone()).unwrap_or_default();
        // Serial as sent on CW: 3 digits (007); {STXC} uses cut numbers (TT7).
        let stx = if self.settings.contest.use_serial { format!("{:03}", self.settings.contest.next_serial) } else { String::new() };
        let cut_serial = |s: &str| s.replace('0', "T").replace('9', "N");
        let cont_tx = [stx.clone(), self.settings.contest.exchange.trim().to_string()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ");
        let cont_rx = [e.srx.trim().to_string(), e.srx_string.trim().to_string()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ");
        let vars: Vec<(&str, String)> = vec![
            ("{MYCALL}", st.callsign.clone()),
            ("{CALL}", e.call.trim().to_string()),
            ("{OPERATOR}", op.clone()),
            ("{RSTC}", cut(&rst)),
            ("{RST}", rst.clone()),
            ("{RSTRC}", cut(&rstr)),
            ("{RSTR}", rstr.clone()),
            // SSTV report (RSV), 595 unless one is filled in.
            ("{RS}", if e.rst_sent.trim().is_empty() { "595".to_string() } else { e.rst_sent.trim().to_string() }),
            ("{NAME}", first(&e.name)),
            ("{OM}", if e.nick.trim().is_empty() { "OM".to_string() } else { e.nick.trim().to_string() }),
            ("{QTH}", e.qth.trim().to_string()),
            ("{GRID}", e.grid.trim().to_string()),
            ("{COUNTRY}", country.clone()),
            ("{MYNAME}", first(&st.name)),
            ("{MYQTH}", st.qth.clone()),
            ("{MYGRID}", st.grid.clone()),
            ("{MYRIG}", st.rig.clone()),
            ("{MYANT}", st.antenna.clone()),
            // Log4OM tokens
            ("<MY_CALL>", st.callsign.clone()),
            ("<MY_OPCALL>", op),
            ("<YOURCALL>", e.call.trim().to_string()),
            ("<CALL>", e.call.trim().to_string()),
            ("<STTXF>", rst.clone()),
            ("<STTX>", cut(&rst)),
            ("<STRXF>", rstr.clone()),
            ("<STRX>", cut(&rstr)),
            ("<HIS_NAME>", first(&e.name)),
            ("<NAME>", first(&e.name)),
            ("<GRID>", e.grid.trim().to_string()),
            ("<COUNTRY>", country),
            ("<MY_NAME>", first(&st.name)),
            ("<MY_QTH>", st.qth.clone()),
            ("<MY_RIG>", st.rig.clone()),
            ("<MY_ANTENNA>", st.antenna.clone()),
            // Contest: serials and exchanges
            ("<CONT_TX>", cont_tx.clone()),
            ("<CONT_RX>", cont_rx.clone()),
            ("{STXC}", cut_serial(&stx)),
            ("{STX}", stx.clone()),
            ("{EXCH}", self.settings.contest.exchange.trim().to_string()),
            ("{SRX}", e.srx.trim().to_string()),
            ("{SRXS}", e.srx_string.trim().to_string()),
        ];
        let mut out = text.to_string();
        for (k, v) in &vars {
            out = out.replace(k, v);
        }
        // Log4OM shorthand: * = my call, ! = their call
        out = out.replace('*', &st.callsign).replace('!', e.call.trim());
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    pub fn send_cw(&mut self, text: String) {
        match &self.tci {
            Some(t) if self.radio.connected => {
                t.send(Command::SendCw(text));
            }
            _ => self.toast("Radio not connected: CW not sent"),
        }
    }

    pub fn send_macro(&mut self, i: usize) {
        if let Some(m) = self.settings.radio.macros.get(i) {
            let t = self.expand_macro(&m.text);
            if !t.is_empty() {
                self.send_cw(t);
            }
        }
    }

    pub fn set_cw_speed(&mut self, wpm: u32) {
        let w = wpm.clamp(5, 60);
        self.settings.radio.cw_speed_wpm = w;
        if let Some(t) = &self.tci {
            t.send(Command::SetCwSpeed(w));
        }
    }

    /// Tune the radio (VFO A) to the given frequency in Hz.
    pub fn tune(&mut self, hz: u64) {
        if let (Some(t), true) = (&self.tci, self.radio.connected) {
            t.send(Command::SetFreq(hz));
            self.tune_target = Some((hz, Instant::now()));
            self.entry.manual = false;
        }
    }

    /// Try the radio again right away (skips the retry wait).
    pub fn retry_radio(&mut self) {
        if let Some(t) = &self.tci {
            t.send(Command::SetAddress(self.settings.radio.tci_address.clone()));
        } else {
            self.start_services();
        }
    }

    /// Band/mode/frequency are coming live from the radio.
    pub fn radio_live(&self) -> bool {
        self.radio.connected && !self.entry.manual
    }

    pub fn stop_cw(&mut self) {
        if let Some(t) = &self.tci {
            t.send(Command::StopCw);
        }
    }

    pub fn start_log4om_import(&mut self) {
        let tx = self.job_tx.clone();
        let c = self.ctx.clone();
        self.busy = Some("Importing from Log4OM (read-only)...".into());
        std::thread::spawn(move || {
            let r = (|| -> anyhow::Result<(usize, usize)> {
                let src = l4o_import::source_from_log4om_config(&l4o_import::default_log4om_config())?;
                let mut qsos = l4o_import::read_all(&src)?;
                let mut store = Store::open(data_dir().join("log.sqlite"))?;
                Ok(store.insert_many(&mut qsos)?)
            })();
            let _ = tx.send(Job::Imported(r));
            c.request_repaint();
        });
    }

    pub fn import_adif(&mut self, path: std::path::PathBuf) {
        let text = match std::fs::read(&path) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => return self.toast(format!("Could not read file: {e}")),
        };
        let mut qsos: Vec<Qso> = logcore::adif::parse(&text).into_iter().filter_map(logcore::adif::to_qso).collect();
        for q in qsos.iter_mut() {
            if q.dxcc.is_none() {
                if let Some(e) = self.cty.lookup(&q.call) {
                    q.dxcc = Some(e.dxcc);
                    q.country = e.name;
                    q.cqz = Some(e.cqz);
                    q.ituz = Some(e.ituz);
                    q.cont = e.cont;
                }
            }
        }
        let Some(store) = self.store.as_mut() else { return };
        match store.insert_many(&mut qsos) {
            Ok((ins, skip)) => {
                self.reload();
                self.toast(format!("Imported {ins} QSOs ({skip} already in the log)"));
            }
            Err(e) => self.toast(format!("Import failed: {e}")),
        }
    }

    pub fn export_adif(&mut self, path: std::path::PathBuf) {
        let rows: Vec<Qso> = if self.filter.trim().is_empty() { self.log.clone() } else { self.filtered.iter().map(|&i| self.log[i].clone()).collect() };
        match std::fs::write(&path, logcore::adif::write_all(&rows)) {
            Ok(()) => self.toast(format!("Exported {} QSOs", rows.len())),
            Err(e) => self.toast(format!("Export failed: {e}")),
        }
    }

    /// Export this contest's QSOs (last CONTEST_DAYS days, so earlier years are left out) as Cabrillo for submission.
    pub fn export_contest(&mut self) {
        let id = self.settings.contest.contest_id.trim().to_string();
        let since = Self::now_utc() - chrono::Duration::days(CONTEST_DAYS);
        let mut qsos: Vec<Qso> = self
            .log
            .iter()
            .take_while(|q| q.start >= since)
            .filter(|q| q.extra.get("CONTEST_ID").map(|s| s.eq_ignore_ascii_case(&id)).unwrap_or(false))
            .cloned()
            .collect();
        if qsos.is_empty() {
            return self.toast(format!("No {id} QSOs in the last {CONTEST_DAYS} days"));
        }
        qsos.sort_by_key(|q| q.start);
        let (ext, text) = ("log", crate::contests::cabrillo(&id, &qsos, &self.settings.station));
        let name = format!("{}-{}-{}.{ext}", self.settings.station.callsign, id, Self::now_utc().format("%Y%m%d"));
        if let Some(p) = rfd::FileDialog::new().set_file_name(&name).save_file() {
            match std::fs::write(&p, text) {
                Ok(()) => self.toast(format!("Exported {} {id} QSOs", qsos.len())),
                Err(e) => self.toast(format!("Export failed: {e}")),
            }
        }
    }

    pub fn reload(&mut self) {
        if let Some(s) = &self.store {
            if let Ok(log) = s.load_all() {
                self.worked = WorkedIndex::build(&log);
                self.log = log;
                self.filter_dirty = true;
            }
        }
    }

    fn poll_jobs(&mut self) {
        while let Ok(job) = self.jobs.try_recv() {
            match job {
                Job::Loaded(Ok(l)) => {
                    self.store = Some(l.store);
                    self.log = l.log;
                    self.worked = l.worked;
                    self.cty = l.cty;
                    self.filter_dirty = true;
                    self.busy = None;
                    let ready = self.started.elapsed();
                    self.ready_in = Some(ready);
                    log::info!("ready in {ready:?} (log load {:?}, {} QSOs)", l.took, self.log.len());
                    if std::env::var_os("QUICKLOG_BENCH").is_some() {
                        println!("READY {} ms; {} QSOs; load {} ms", ready.as_millis(), self.log.len(), l.took.as_millis());
                        if std::env::var("QUICKLOG_BENCH").as_deref() == Ok("exit") {
                            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    if let Some(b) = &l.restored {
                        self.toast(format!("Your log file was empty, so it was restored from backup {}", b.file_name().unwrap_or_default().to_string_lossy()));
                    }
                    backup_in_background(self.log.len());
                    self.maybe_refresh_cty();
                    if !self.entry.call.is_empty() {
                        self.on_call_changed();
                    }
                }
                Job::Loaded(Err(e)) => {
                    self.busy = None;
                    self.toast(format!("Could not open the log: {e}"));
                }
                Job::Imported(r) => {
                    self.busy = None;
                    match r {
                        Ok((ins, skip)) => {
                            self.reload();
                            self.toast(format!("Imported {ins} QSOs from Log4OM ({skip} already present)"));
                        }
                        Err(e) => self.toast(format!("Log4OM import failed: {e}")),
                    }
                }
                Job::CtyUpdated(Ok(db)) => {
                    self.cty = db;
                    self.toast("Country file updated");
                }
                Job::CtyUpdated(Err(e)) => log::warn!("country file update failed: {e}"),
                Job::ScpUpdated(s) => {
                    self.toast(format!("Super Check Partial list updated ({} calls)", s.len()));
                    self.scp = s;
                }
            }
        }
    }

    /// Refresh the country file in the background when it's over two weeks old.
    fn maybe_refresh_cty(&mut self) {
        let old = std::fs::metadata(cty_path())
            .and_then(|m| m.modified())
            .map(|t| t.elapsed().unwrap_or_default() > Duration::from_secs(14 * 86400))
            .unwrap_or(true);
        if old || self.cty.is_empty() {
            let tx = self.job_tx.clone();
            let c = self.ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Job::CtyUpdated(download_cty()));
                c.request_repaint();
            });
        }
    }

    fn maybe_refresh_scp(&mut self) {
        if self.scp_checked || !(self.settings.contest.enabled && self.settings.contest.super_check) {
            return;
        }
        self.scp_checked = true;
        let tx = self.job_tx.clone();
        let c = self.ctx.clone();
        std::thread::spawn(move || {
            if let Some(s) = crate::scp::refresh_if_old() {
                let _ = tx.send(Job::ScpUpdated(s));
                c.request_repaint();
            }
        });
    }

    fn poll_radio(&mut self) {
        if let Some(t) = &self.tci {
            let was = self.radio.connected;
            let clicks = self.radio.spot_click_seq;
            self.radio = t.snapshot();
            // A new click on a panorama spot (seq rises) while the link was already up.
            if self.radio.spot_click_seq > clicks && was {
                if let (true, Some((call, _hz))) = (self.settings.radio.call_from_spot_click, self.radio.spot_click.clone()) {
                    if call != self.entry.call.trim() {
                        self.entry.call = call.clone();
                        self.on_call_changed();
                        self.entry.focus_call = true;
                    }
                }
            }
            if self.radio.connected != was {
                journal(&format!("radio {}: {} {} Hz {}", if self.radio.connected { "connected" } else { "disconnected" }, self.radio.device, self.radio.vfo_a_hz, self.radio.mode));
                if was {
                    // Lost a working link: say so clearly, keep the last values as a manual starting point.
                    self.toast("Radio disconnected: frequency, band and mode are no longer live");
                    self.radio_lost_at = Some(Instant::now());
                } else {
                    if self.radio_lost_at.take().is_some() {
                        self.toast("Radio reconnected");
                    }
                }
            }
        }
        if self.radio.connected && !self.entry.manual {
            // FREQ = where we transmit; FREQ_RX = where we listen (only when split).
            if let Some(khz) = self.radio.tx_khz() {
                self.entry.freq_khz = format!("{khz:.3}");
                if let Some(b) = band::band_for_khz(khz) {
                    self.entry.band = b.to_string();
                }
            }
            self.entry.freq_rx_khz = if self.radio.is_split() {
                self.radio.freq_khz().map(|k| format!("{k:.3}")).unwrap_or_default()
            } else {
                String::new()
            };
            let m = self.radio.log_mode();
            // Keep FT4 etc. if the operator picked a digital mode and the radio says DIG.
            if !m.is_empty() && !(m == "FT8" && logcore::model::ModeClass::of(&self.entry.mode) == logcore::model::ModeClass::Digital) {
                self.entry.mode = m.to_string();
            }
            if self.radio.cw_speed_wpm > 0 {
                self.settings.radio.cw_speed_wpm = self.radio.cw_speed_wpm;
            }
        }
    }

    /// Start or stop the CW decoder with its panel and the radio link, and keep it told
    /// where the VFO and the panorama are.
    fn poll_cwrx(&mut self) {
        let want = self.settings.appearance.show_cw_decoder && self.tci.is_some() && self.radio.connected;
        match (&self.cwrx, want) {
            (None, true) => {
                if let Some(t) = &self.tci {
                    self.cwrx_rx = self.receiver_for(self.settings.appearance.cw_decoder_rx);
                    self.cwrx = Some(crate::cwrx::CwRx::start(t, self.cwrx_rx, notifier(&self.ctx)));
                    self.cwrx_radio = (0, 0);
                }
            }
            (Some(_), false) => {
                self.cwrx = None;
                if let Some(t) = &self.tci {
                    t.send(Command::IqStop);
                }
            }
            _ => {}
        }
        if let Some(rx) = &self.cwrx {
            rx.guess.store(self.settings.appearance.cw_decoder_guess, std::sync::atomic::Ordering::Relaxed);
            let a = &self.settings.appearance;
            if let Ok(mut o) = rx.opts.lock() {
                *o = crate::cwrx::Opts { mode: a.cw_decoder_reading.mode(), hand_sent: a.cw_decoder_hand_sent, dim: a.cw_decoder_dim };
            }
            // Another receiver chosen: its I/Q instead (the old stream is stopped).
            let n = self.receiver_for(self.settings.appearance.cw_decoder_rx);
            if n != self.cwrx_rx {
                self.cwrx_rx = n;
                if let Some(t) = &self.tci {
                    rx.listen(t, n);
                }
                self.cwrx_radio = (0, 0);
            }
            let now = self.rx_vfo_dds(n);
            if now != self.cwrx_radio {
                self.cwrx_radio = now;
                rx.send(crate::cwrx::Ctl::Radio { vfo: now.0, dds: now.1 });
            }
        }
    }

    /// The receiver to use for a saved choice (TCI trx): the choice, unless the radio has
    /// said it has fewer receivers, then RX1.
    pub fn receiver_for(&self, wanted: u32) -> u32 {
        let n = self.radio.trx_count.min(radio::MAX_RX);
        if wanted < radio::MAX_RX && (n == 0 || wanted < n) {
            wanted
        } else {
            0
        }
    }

    /// Receiver `n`'s VFO A and panorama centre, Hz (0 until the radio has said).
    pub fn rx_vfo_dds(&self, n: u32) -> (u64, u64) {
        if n == 0 {
            (self.radio.vfo_a_hz, self.radio.dds_hz)
        } else {
            self.radio.receiver(n).map(|r| (r.vfo_a_hz, r.dds_hz)).unwrap_or((0, 0))
        }
    }

    /// Run the SSTV receiver while its window is open, fed by whichever TCI link is up;
    /// the CW decoder pauses while a picture comes in, to save CPU (unless turned off).
    fn poll_sstv(&mut self) {
        let want = self.settings.appearance.show_sstv;
        match (&self.sstv, want) {
            (None, true) => {
                let rx = crate::sstv::SstvRx::start(notifier(&self.ctx));
                // Test hook: QUICKLOG_SSTV_WAV=file decodes a recording when the window opens.
                rx.send(crate::sstv::Ctl::Mode(sstv::modes::by_name(&self.settings.appearance.sstv_mode)));
                if let Some(f) = std::env::var_os("QUICKLOG_SSTV_WAV") {
                    rx.send(crate::sstv::Ctl::File(f.into()));
                }
                // QUICKLOG_SSTV_PLAY=file plays a recording in as live radio audio.
                if let Some(f) = std::env::var_os("QUICKLOG_SSTV_PLAY") {
                    rx.play_file(f.into());
                }
                self.sstv = Some(rx);
                self.sstv_tci = (0, 0);
            }
            (Some(_), false) => {
                self.sstv = None;
                if let Some(t) = &self.tci {
                    t.send(Command::AudioStop);
                }
            }
            _ => {}
        }
        if let Some(rx) = &self.sstv {
            let link = self.tci.as_ref().map(|t| Arc::as_ptr(&t.state) as usize).unwrap_or(0);
            let n = self.receiver_for(self.settings.appearance.sstv_rx);
            if (link, n) != self.sstv_tci {
                self.sstv_tci = (link, n);
                if let Some(t) = &self.tci {
                    rx.attach(t, n);
                }
            }
        }
        let busy = self.settings.appearance.sstv_pause_cw && self.sstv.as_ref().is_some_and(|s| s.receiving());
        if let Some(c) = &self.cwrx {
            c.paused.store(busy, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn poll_lookups(&mut self) {
        while let Ok(r) = self.lookup.replies.try_recv() {
            if let Reply::Found(info) = &r {
                self.apply_info_to_edit(info);
            }
            let cur = self.entry.call.trim().to_ascii_uppercase();
            match r {
                Reply::Found(info) if info.call.eq_ignore_ascii_case(&cur) || self.entry.looked_up == cur => self.apply_info(info),
                Reply::NotFound(c) if c == cur => self.entry.lookup_note = "Not found online".into(),
                Reply::Error(c, e) if c == cur => self.entry.lookup_note = e,
                _ => {}
            }
        }
        // Debounced online lookup while typing.
        let call = self.entry.call.trim().to_ascii_uppercase();
        let idle = self.entry.last_edit.map(|t| t.elapsed() > Duration::from_millis(450)).unwrap_or(false);
        if call.len() >= 3 && idle && self.entry.looked_up != call && lookup::looks_complete(&call) {
            self.entry.looked_up = call.clone();
            self.entry.lookup_note.clear();
            // Previous QSOs give an instant name.
            if self.entry.name.is_empty() {
                if let Some(c) = self.worked.call(&call) {
                    self.entry.name = c.last_name.clone();
                    self.entry.auto_name = c.last_name.clone();
                    self.entry.fill_auto_nick();
                }
            }
            if let Some(i) = self.lookup.cached(&call) {
                self.apply_info(i);
            } else if self.settings.lookups.any() {
                self.entry.lookup_note = "Looking up...".into();
                self.lookup.request(&call);
            } else {
                self.entry.lookup_note = "No QRZ.com or HamQTH login: add one in Settings > Lookups".into();
            }
        } else if call.len() >= 3 && !idle {
            self.ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    /// Call changed in the edit window: re-resolve the entity and refresh name/QTH/grid
    /// that still belong to the old call (cache first, otherwise ask online).
    pub fn edit_call_changed(&mut self) {
        let Some((q, _)) = self.editing.as_mut() else { return };
        let call = q.call.trim().to_ascii_uppercase();
        if call.len() < 3 {
            return;
        }
        if let Some(e) = self.cty.lookup(&call) {
            q.dxcc = Some(e.dxcc);
            q.country = e.name;
            q.cqz = Some(e.cqz);
            q.ituz = Some(e.ituz);
            q.cont = e.cont;
        }
        if let Some(i) = self.lookup.cached(&call) {
            self.apply_info_to_edit(&i);
        } else if self.settings.lookups.any() {
            self.lookup.request(&call);
        }
    }

    fn apply_info_to_edit(&mut self, i: &CallInfo) {
        let (Some((q, _)), Some(orig)) = (self.editing.as_mut(), self.edit_orig.as_ref()) else { return };
        if !i.call.eq_ignore_ascii_case(q.call.trim()) || q.call.trim().eq_ignore_ascii_case(&orig.call) {
            return;
        }
        // Replace only details that weren't edited by hand in this window.
        for (field, was, new) in [(&mut q.name, &orig.name, &i.name), (&mut q.qth, &orig.qth, &i.qth), (&mut q.grid, &orig.grid, &i.grid)] {
            if field.is_empty() || field == was {
                *field = new.clone();
            }
        }
        if !i.state.is_empty() {
            q.state = i.state.clone();
        }
    }

    fn apply_info(&mut self, i: CallInfo) {
        let e = &mut self.entry;
        // Fill (or refresh) fields that are empty or were filled automatically.
        for (field, auto, new) in [(&mut e.name, &mut e.auto_name, &i.name), (&mut e.qth, &mut e.auto_qth, &i.qth), (&mut e.grid, &mut e.auto_grid, &i.grid)] {
            if !new.is_empty() && (field.is_empty() || *field == *auto) {
                *field = new.clone();
                *auto = new.clone();
            }
        }
        e.fill_auto_nick();
        e.lookup_note = format!("from {}", i.source);
        e.info = Some(i);
    }

    fn poll_wsjtx(&mut self) {
        let mut events: Vec<wsjtx::Event> = Vec::new();
        for l in [&self.wsjtx, &self.wsjtx_multi].into_iter().flatten() {
            events.extend(l.events.try_iter());
        }
        for ev in events {
            match ev {
                wsjtx::Event::Status(s) => {
                    self.digital_clients.insert(s.id.clone(), Instant::now());
                    self.wsjtx_status = Some(s);
                }
                wsjtx::Event::Heartbeat { id } => {
                    self.digital_clients.insert(id, Instant::now());
                }
                wsjtx::Event::Closed { id } => {
                    self.digital_clients.remove(&id);
                    if self.wsjtx_status.as_ref().map(|s| s.id == id).unwrap_or(false) {
                        self.wsjtx_status = None;
                    }
                }
                // Decodes aren't shown (JTDX/GridTracker already do that).
                wsjtx::Event::Logged(lq) => {
                    self.digital_clients.insert(lq.id.clone(), Instant::now());
                    if self.settings.digital.auto_log {
                        let mut q = self.qso_from_wsjtx(&lq);
                        q.notes = note_source(&q.notes, &lq.id);
                        self.add_digital_qso(q);
                    }
                }
                wsjtx::Event::LoggedAdif(text) => {
                    if self.settings.digital.auto_log {
                        for rec in logcore::adif::parse(&text) {
                            if let Some(q) = logcore::adif::to_qso(rec) {
                                let mut q = self.complete_digital_qso(q);
                                // Which program sent it: its ADIF PROGRAMID, else the one we
                                // last heard from, else a generic name.
                                let src = q
                                    .extra
                                    .get("PROGRAMID")
                                    .cloned()
                                    .or_else(|| self.digital_clients.iter().max_by_key(|(_, t)| **t).map(|(n, _)| n.clone()))
                                    .unwrap_or_else(|| "WSJT-X/JTDX".into());
                                self.digital_clients.insert(src.clone(), Instant::now());
                                q.notes = note_source(&q.notes, &src);
                                self.add_digital_qso(q);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Fill in what a digital program's ADIF may leave out (country, zones, station).
    fn complete_digital_qso(&self, mut q: Qso) -> Qso {
        let st = &self.settings.station;
        if q.station_call.is_empty() {
            q.station_call = st.callsign.clone();
        }
        if q.operator.is_empty() {
            q.operator = q.station_call.clone();
        }
        if q.my_grid.is_empty() {
            q.my_grid = st.grid.clone();
        }
        if q.dxcc.is_none() {
            if let Some(e) = self.cty.lookup(&q.call) {
                q.country = e.name;
                q.dxcc = Some(e.dxcc);
                q.cqz = Some(e.cqz);
                q.ituz = Some(e.ituz);
                q.cont = e.cont;
            }
        }
        if q.name.is_empty() {
            if let Some(c) = self.worked.call(&q.call) {
                q.name = c.last_name.clone();
            }
        }
        for svc in ["QSL", "LOTW", "EQSL", "QRZCOM", "CLUBLOG"] {
            q.confirmation_mut(svc);
        }
        q
    }

    /// Log a QSO reported by WSJT-X/JTDX, once: the same QSO can arrive by more than one
    /// route (binary "logged", ADIF, multicast), so a repeat within 2 minutes is ignored.
    fn add_digital_qso(&mut self, q: Qso) {
        let dup = self.log.iter().take(200).any(|x| {
            x.call.eq_ignore_ascii_case(&q.call) && x.band.eq_ignore_ascii_case(&q.band) && (x.start - q.start).num_seconds().abs() <= 120
        });
        if dup {
            return;
        }
        journal(&format!("digital QSO logged: {} {} {} {}", q.call, q.band, q.mode, q.start));
        self.add_qso(q);
    }

    fn qso_from_wsjtx(&self, l: &wsjtx::Logged) -> Qso {
        let st = &self.settings.station;
        let khz = l.tx_freq_hz as f64 / 1000.0;
        let mut q = Qso {
            call: l.dx_call.to_ascii_uppercase(),
            start: l.time_on.or(l.time_off).unwrap_or_else(Self::now_utc),
            end: l.time_off,
            band: band::band_for_khz(khz).unwrap_or("").into(),
            mode: l.mode.to_ascii_uppercase(),
            freq_khz: Some(khz),
            rst_sent: l.report_sent.clone(),
            rst_rcvd: l.report_rcvd.clone(),
            grid: l.dx_grid.clone(),
            name: l.name.clone(),
            comment: l.comments.clone(),
            station_call: if l.my_call.is_empty() { st.callsign.clone() } else { l.my_call.clone() },
            operator: if l.operator.is_empty() { st.callsign.clone() } else { l.operator.clone() },
            my_grid: if l.my_grid.is_empty() { st.grid.clone() } else { l.my_grid.clone() },
            tx_pwr: l.tx_power.trim().parse().ok().or((st.power_w > 0.0).then_some(st.power_w)),
            ..Default::default()
        };
        if q.name.is_empty() {
            if let Some(c) = self.worked.call(&q.call) {
                q.name = c.last_name.clone();
            }
        }
        if let Some(e) = self.cty.lookup(&q.call) {
            q.country = e.name;
            q.dxcc = Some(e.dxcc);
            q.cqz = Some(e.cqz);
            q.ituz = Some(e.ituz);
            q.cont = e.cont;
        }
        for svc in ["QSL", "LOTW", "EQSL", "QRZCOM", "CLUBLOG"] {
            q.confirmation_mut(svc);
        }
        q
    }

    pub fn refilter(&mut self) {
        let c = &self.settings.contest;
        let key = (c.enabled, c.contest_id.trim().to_ascii_uppercase());
        if key != self.filter_contest {
            self.filter_contest = key;
            self.filter_dirty = true;
        }
        if !self.filter_dirty {
            return;
        }
        self.filter_dirty = false;
        let f = self.filter.trim().to_ascii_uppercase();
        // Contest mode: only this contest's QSOs.
        let (contest_on, cid) = self.filter_contest.clone();
        if contest_on {
            let since = Self::now_utc() - chrono::Duration::days(CONTEST_DAYS);
            self.filtered = self
                .log
                .iter()
                .enumerate()
                .take_while(|(_, q)| q.start >= since)
                .filter(|(_, q)| !cid.is_empty() && q.extra.get("CONTEST_ID").map(|c| c.eq_ignore_ascii_case(&cid)).unwrap_or(false))
                .filter(|(_, q)| f.is_empty() || q.call.contains(&f) || q.band.eq_ignore_ascii_case(&f) || q.mode.eq_ignore_ascii_case(&f))
                .map(|(i, _)| i)
                .collect();
            return;
        }
        self.filtered = if f.is_empty() {
            (0..self.log.len()).collect()
        } else {
            self.log
                .iter()
                .enumerate()
                .filter(|(_, q)| {
                    q.call.contains(&f) || q.country.to_ascii_uppercase().contains(&f) || q.band.eq_ignore_ascii_case(&f) || q.mode.eq_ignore_ascii_case(&f) || q.name.to_ascii_uppercase().contains(&f) || q.extra.get("CONTEST_ID").map(|c| c.to_ascii_uppercase().contains(&f)).unwrap_or(false)
                })
                .map(|(i, _)| i)
                .collect()
        };
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        use egui::Key;
        let (tab, shift) = ctx.input(|i| (i.key_pressed(Key::Tab), i.modifiers.shift));
        let (esc, fkeys, pgup, pgdn, ctrl_enter, del) = ctx.input(|i| {
            let f = [Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12];
            let pressed = f.iter().position(|k| i.key_pressed(*k));
            (
                i.key_pressed(Key::Escape),
                pressed,
                i.key_pressed(Key::PageUp),
                i.key_pressed(Key::PageDown),
                // Ctrl is accepted on the Mac too, where `command` is Cmd.
                (i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift) && i.key_pressed(Key::Enter),
                i.key_pressed(Key::Delete),
            )
        });
        let modal_open = self.draft.is_some() || self.editing.is_some() || self.confirm_delete.is_some();
        if modal_open {
            return;
        }
        if let Some(i) = fkeys {
            self.send_macro(i);
        }
        if pgup {
            self.set_cw_speed(self.settings.radio.cw_speed_wpm + 2);
        }
        if pgdn {
            self.set_cw_speed(self.settings.radio.cw_speed_wpm.saturating_sub(2));
        }
        // Esc: first stop any CW being sent (TCI cw_macros_stop); only an Esc while
        // nothing is transmitting clears the QSO.
        // Esc only ever stops CW (and closes the Type CW window when nothing is sending).
        // Clearing the QSO needs Shift+Esc (Mac and PC alike), so it can't happen by accident.
        // Ctrl+Esc is left alone: on Windows it opens the Start menu. The Shift is read from
        // the Esc event itself too, as the frame's modifier state can lag the key on macOS.
        let clear_mods = ctx.input(|i| {
            i.modifiers.shift
                || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Escape, pressed: true, modifiers, .. } if modifiers.shift))
        });
        if esc && ctx.input(|i| i.modifiers.any()) {
            // Diagnostic: a modified Esc that doesn't clear on the Mac needs the raw state.
            ctx.input(|i| journal(&format!("Esc with modifiers {:?}: clear={clear_mods}", i.modifiers)));
        }
        if esc && clear_mods {
            self.clear_entry();
        } else if esc {
            if self.radio.connected && (self.radio.cw_busy() || self.radio.ptt) {
                self.toast("CW stopped");
            } else if self.cw_window {
                self.cw_window = false;
                self.entry.focus_call = true;
            }
            if self.radio.connected {
                self.stop_cw(); // harmless when idle; makes Esc a dependable stop
            }
        }
        // Alt+K opens the "Type CW" window.
        if ctx.input(|i| i.modifiers.alt && i.key_pressed(Key::K)) {
            self.cw_window = true;
            self.cw_window_focus = true;
        }
        if tab {
            ui::entry::tab_to_next(ctx, shift, self.radio_live(), self.settings.contest.enabled);
        }
        // Only Ctrl+Enter / Shift+Enter (Cmd+Enter too on Mac) logs the QSO; plain Enter never
        // does, so a stray Enter can't log a half-typed contact.
        if ctrl_enter {
            self.log_entry();
        }
        // Delete key on a selected logbook row (when not typing).
        if del && ctx.memory(|m| m.focused()).is_none() {
            if let Some(id) = self.selected {
                self.confirm_delete = Some(id);
            }
        }
    }
}

/// Add "Logged from JTDX" (etc.) to a QSO's notes.
fn note_source(notes: &str, program: &str) -> String {
    let tag = format!("Logged from {program}");
    if notes.trim().is_empty() { tag } else { format!("{} | {tag}", notes.trim()) }
}

impl App {
    /// Digital programs heard from in the last 45 s (they send a heartbeat every 15 s).
    pub fn digital_connected(&self) -> Vec<String> {
        self.digital_clients.iter().filter(|(_, t)| t.elapsed().as_secs() < 45).map(|(n, _)| n.clone()).collect()
    }

    /// Shrink the main window if it is bigger than the screen (e.g. the 1440×900 default on a laptop),
    /// so its top and bottom aren't hidden under the menu bar or Dock.
    fn fit_to_screen(&mut self, ctx: &egui::Context) {
        // Wait a few frames: at the very start the sizes can still be in physical pixels
        // (before the Retina scale is known), which once made the window twice too big.
        if ctx.cumulative_pass_nr() < 5 {
            return;
        }
        let (monitor, inner) = ctx.input(|i| (i.viewport().monitor_size, i.viewport().inner_rect));
        let (Some(m), Some(r)) = (monitor, inner) else { return };
        self.fit_checked = true;
        // Both in points. Leave room for the title bar, menu bar and Dock (or the Windows taskbar).
        let avail = egui::vec2(m.x - 20.0, m.y - 140.0);
        let size = r.size();
        let fit = egui::vec2(size.x.min(avail.x), size.y.min(avail.y));
        // Only ever shrink, and only if it is clearly too big.
        if fit.x < size.x - 1.0 || fit.y < size.y - 1.0 {
            journal(&format!("window {size:?} bigger than screen {m:?}: shrinking to {fit:?}"));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fit));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(10.0, 40.0)));
        }
    }

    /// Never let the window grow past what the GPU can draw (wgpu stops the app if it does).
    /// Re-checked when the screen scale changes, e.g. after moving to another monitor.
    fn cap_window_size(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let ppp = ctx.pixels_per_point();
        if ppp == self.capped_for_ppp {
            return;
        }
        let Some(side) = frame.wgpu_render_state().map(|rs| rs.device.limits().max_texture_dimension_2d) else { return };
        self.capped_for_ppp = ppp;
        let max = (side as f32 - 64.0) / ppp;
        self.max_window_pts = max;
        ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(max, max)));
    }

    /// QUICKLOG_SHOT=path.png [QUICKLOG_CALL=VK9XY] [QUICKLOG_THEME=dark|light]: render, save a PNG, exit.
    fn dev_screenshot(&mut self, ctx: &egui::Context) {
        let Ok(path) = std::env::var("QUICKLOG_SHOT") else { return };
        if self.store.is_none() {
            return;
        }
        self.shot_frames += 1;
        if self.shot_frames == 1 {
            match std::env::var("QUICKLOG_THEME").as_deref() {
                Ok("dark") => ctx.set_theme(egui::ThemePreference::Dark),
                Ok("light") => ctx.set_theme(egui::ThemePreference::Light),
                _ => {}
            }
            if std::env::var("QUICKLOG_OPEN").as_deref() == Ok("typecw") {
                self.cw_window = true;
                self.cw_window_focus = true;
                self.cw_sent_lines = vec!["CQ CQ DE 9V1ZV 9V1ZV K".into(), "JA1ABC 5NN 28".into()];
            }
            if std::env::var("QUICKLOG_OPEN").as_deref() == Ok("sstvsend") {
                self.sstv_ui.send = true;
            }
            if std::env::var("QUICKLOG_OPEN").is_ok_and(|v| v.starts_with("sstv")) {
                // Drawn inside the main window so the screenshot has it.
                ctx.set_embed_viewports(true);
                self.settings.appearance.show_sstv = true;
            }
            if std::env::var("QUICKLOG_OPEN").as_deref() == Ok("settings") {
                self.draft = Some((self.settings.clone(), SettingsPage::RadioCw));
            }
            if let Some((w, h)) = std::env::var("QUICKLOG_SIZE").ok().and_then(|s| {
                let (a, b) = s.split_once('x')?;
                Some((a.parse::<f32>().ok()?, b.parse::<f32>().ok()?))
            }) {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
            }
            if let Ok(c) = std::env::var("QUICKLOG_CALL") {
                self.entry.call = c;
                self.on_call_changed();
                self.entry.last_edit = Some(Instant::now() - Duration::from_secs(2));
            }
        }
        ctx.request_repaint();
        let at: u32 = std::env::var("QUICKLOG_SHOT_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
        if self.shot_frames == at {
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.size;
                let mut buf = Vec::with_capacity(w * h * 4);
                for px in &img.pixels {
                    buf.extend_from_slice(&px.to_array());
                }
                if let Ok(f) = std::fs::File::create(&path) {
                    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
                    e.set_color(png::ColorType::Rgba);
                    e.set_depth(png::BitDepth::Eight);
                    if let Ok(mut wr) = e.write_header() {
                        let _ = wr.write_image_data(&buf);
                    }
                }
                c2.send_viewport_cmd(egui::ViewportCommand::Close);
            });
        }
    }
}

trait ZeroNanos {
    fn with_nanosecond_zero(self) -> Self;
}
impl ZeroNanos for NaiveDateTime {
    fn with_nanosecond_zero(self) -> Self {
        use chrono::Timelike;
        self.with_nanosecond(0).unwrap_or(self)
    }
}


impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.cap_window_size(ctx, frame);
        if !self.closing && ctx.input(|i| i.viewport().close_requested()) {
            self.closing = true;
            self.sstv_open_at_close = self.settings.appearance.show_sstv;
            journal("main window was asked to close");
        }
        self.poll_jobs();
        self.poll_radio();
        self.poll_cwrx();
        self.poll_sstv();
        self.poll_lookups();
        self.poll_wsjtx();
        self.poll_sync();
        self.poll_uploads(ctx);
        self.maybe_refresh_scp();
        self.keyboard(ctx);
        self.toasts.retain(|(_, t)| t.elapsed() < Duration::from_secs(5));
        if !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.dev_screenshot(ctx);
        // keep the UTC clock ticking
        ctx.request_repaint_after(Duration::from_millis(1000));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.fit_checked {
            self.fit_to_screen(ui.ctx());
        }
        ui::draw(self, ui);
    }

    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        let _ = self.settings.save();
    }

    fn on_exit(&mut self) {
        journal("closing");
        // A window closed by the shutdown itself (Windows closes owned windows with the main
        // one, in either order) stays open for next time; one the operator closed a while
        // before quitting stays closed.
        let just_closed = self.sstv_ui.closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
        if !self.settings.appearance.show_sstv && (self.sstv_open_at_close || just_closed) {
            journal("SSTV window was open at close: it opens again next time");
            self.settings.appearance.show_sstv = true;
        }
        let _ = self.settings.save();
        // "Upload on close": one last pass (QRZ gets ~25 s; TQSL finishes in its own process).
        let u = self.settings.uploads.clone();
        if u.on_close && (u.qrz_enabled || u.lotw_enabled) {
            self.uploads = None;
            let (mut a, mut b) = (None, None);
            match crate::uploads::run_once(&u, &mut a, &mut b, true, &|_| {}) {
                Ok(Some(crate::uploads::Event::Changed { summary, .. })) => journal(&format!("on close: {summary}")),
                Err(e) => journal(&format!("on close upload error: {e:#}")),
                _ => {}
            }
        }
        self.cwrx = None;
        self.sstv = None;
        self.tci = None;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reports() {
        use super::App;
        assert_eq!(App::fit_report("USB", ""), "59");
        assert_eq!(App::fit_report("USB", "579"), "57");
        assert_eq!(App::fit_report("CW", ""), "599");
        assert_eq!(App::fit_report("CW", "57"), "579");
        assert_eq!(App::fit_report("RTTY", ""), "599");
        assert_eq!(App::fit_report("FT8", ""), "-10");
        assert_eq!(App::fit_report("FT8", "-15"), "-15");
    }

    #[test]
    fn cut_numbers() {
        let cut = |r: &str| r.replace('9', "N").replace('0', "T");
        assert_eq!(cut("599"), "5NN");
        assert_eq!(cut("579"), "57N");
    }
}

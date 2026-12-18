//! Settings: one window, six plainly named pages.

use crate::app::{App, SettingsPage};
use crate::settings::{Macro, ThemeChoice};
use crate::theme;
use egui::{RichText, TextEdit};

pub fn window(app: &mut App, ctx: &egui::Context) {
    let db_test = app.db_test.clone();
    let upload_test = app.upload_test.clone();
    let Some((draft, page)) = app.draft.as_mut() else { return };
    let mut open = true;
    let mut apply = false;
    let mut cancel = false;
    // Fit the window to the screen at any size/zoom so it never opens cropped.
    let screen = ctx.content_rect();
    let body_h = (screen.height() - 150.0).clamp(140.0, 520.0);
    egui::Window::new("Settings")
        .collapsible(false)
        .open(&mut open)
        .default_width(720.0_f32.min(screen.width() - 40.0))
        .min_width(420.0_f32.min(screen.width() - 20.0))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(screen.center())
        .max_height(screen.height() - 20.0)
        .constrain(true)
        .show(ctx, |ui| {
            // Cap the body's height: the vertical separator fills whatever height it is given,
            // which otherwise grows the window to the screen and pushes Save/Cancel off it.
            let w = ui.available_width();
            ui.allocate_ui(egui::vec2(w, body_h), |ui| ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    for (p, name) in [
                        (SettingsPage::Station, "Station"),
                        (SettingsPage::RadioCw, "Radio & CW"),
                        (SettingsPage::Lookups, "Lookups"),
                        (SettingsPage::Digital, "Digital modes"),
                        (SettingsPage::Database, "Database"),
                        (SettingsPage::Uploads, "Uploads"),
                        (SettingsPage::Appearance, "Appearance"),
                    ] {
                        ui.selectable_value(page, p, name);
                    }
                });
                let sep = ui.separator();
                // Carry the line down to the separator under the body (item spacing + half
                // that separator's own spacing).
                let reach = ui.spacing().item_spacing.y + 3.0;
                ui.painter().vline(sep.rect.center().x, sep.rect.bottom()..=sep.rect.bottom() + reach, ui.visuals().widgets.noninteractive.bg_stroke);
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical().max_height(body_h).show(ui, |ui| match page {
                        SettingsPage::Station => station(ui, draft),
                        SettingsPage::RadioCw => radio(ui, draft),
                        SettingsPage::Lookups => lookups(ui, draft),
                        SettingsPage::Digital => digital(ui, draft),
                        SettingsPage::Database => database(ui, draft, &db_test),
                        SettingsPage::Uploads => uploads(ui, draft, &upload_test),
                        SettingsPage::Appearance => appearance(ui, draft),
                    });
                });
            }));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Save").strong()).clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
                ui.label(RichText::new(format!("Saved to {}", crate::settings::Settings::path().display())).small().weak());
            });
        });
    if apply {
        let (s, _) = app.draft.take().unwrap();
        let restart = s.radio.tci_enabled != app.settings.radio.tci_enabled
            || s.radio.tci_address != app.settings.radio.tci_address
            || s.digital != app.settings.digital;
        let creds = s.lookups != app.settings.lookups;
        let db_changed = s.database != app.settings.database;
        let up_changed = s.uploads != app.settings.uploads;
        app.settings = s;
        let _ = app.settings.save();
        theme::apply(ctx, &app.settings.appearance);
        if restart {
            app.start_services();
        }
        if db_changed && !restart {
            app.restart_sync();
        }
        if up_changed && !restart {
            app.restart_uploads();
        }
        if creds {
            app.lookup.set_credentials(app.settings.lookups.clone());
            app.entry.looked_up.clear();
        }
        app.toast("Settings saved");
    } else if cancel || !open {
        app.draft = None;
        theme::apply(ctx, &app.settings.appearance);
    }
}

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([14.0, 8.0]).show(ui, add);
}

fn text(ui: &mut egui::Ui, label: &str, v: &mut String) {
    ui.label(label);
    ui.add(TextEdit::singleline(v).desired_width(240.0));
    ui.end_row();
}

fn password(ui: &mut egui::Ui, label: &str, v: &mut String) {
    ui.label(label);
    ui.add(TextEdit::singleline(v).password(true).desired_width(240.0));
    ui.end_row();
}

fn station(ui: &mut egui::Ui, s: &mut crate::settings::Settings) {
    ui.heading("Station");
    grid(ui, "st", |ui| {
        let st = &mut s.station;
        text(ui, "Callsign", &mut st.callsign);
        text(ui, "Operator (if different)", &mut st.operator);
        text(ui, "Grid locator", &mut st.grid);
        text(ui, "Name", &mut st.name);
        text(ui, "QTH", &mut st.qth);
        text(ui, "Radio", &mut st.rig);
        text(ui, "Antenna", &mut st.antenna);
        ui.label("Power (W)");
        ui.add(egui::DragValue::new(&mut st.power_w).range(0.0..=2000.0));
        ui.end_row();
    });
}

fn radio(ui: &mut egui::Ui, s: &mut crate::settings::Settings) {
    ui.heading("Radio & CW");
    ui.label(RichText::new("QuickLog talks to ExpertSDR directly over TCI and connects automatically, including the CW keyer.").weak());
    grid(ui, "radio", |ui| {
        ui.label("Connect to radio");
        ui.checkbox(&mut s.radio.tci_enabled, "TCI (ExpertSDR2/3)");
        ui.end_row();
        text(ui, "TCI address", &mut s.radio.tci_address);
        ui.label("Spots");
        ui.checkbox(&mut s.radio.call_from_spot_click, "Clicking a spot on the ExpertSDR panorama fills in the callsign");
        ui.end_row();
        ui.label("CW speed (wpm)");
        ui.add(egui::DragValue::new(&mut s.radio.cw_speed_wpm).range(5..=60));
        ui.end_row();
        ui.label("SSTV / WeFax");
        ui.checkbox(&mut s.appearance.sstv_smoothing, "Smooth noise in SSTV pictures")
            .on_hover_text("Weak pictures are smoothed (colour more than brightness) so they lose their confetti colours. Off: pictures are kept as received. Each picture's Smoothing slider still changes it afterwards.");
        ui.end_row();
        ui.label("");
        ui.checkbox(&mut s.appearance.sstv_pause_cw, "Pause the CW decoder while a picture comes in")
            .on_hover_text("Saves CPU while an SSTV picture or WeFax chart is received. Off: the CW decoder keeps running.");
        ui.end_row();
    });
    ui.add_space(8.0);
    ui.label(RichText::new("CW macros (F1–F12)").strong());
    ui.label(RichText::new("Log4OM tokens (*, !, <STTX>, <NAME>, <MY_QTH> ...) work too, so macros can be pasted from Log4OM.").small().weak());
    egui::Grid::new("vars").num_columns(2).spacing([10.0, 2.0]).show(ui, |ui| {
        for (v, d) in [
            ("{CALL}   !", "their callsign"),
            ("{MYCALL}   *", "your callsign ({OPERATOR} for the operator)"),
            ("{RST}   <STTXF>", "report sent, long form (599)"),
            ("{RSTC}   <STTX>", "report sent, short / cut numbers (5NN)"),
            ("{RSTR} {RSTRC}", "report received, long / short"),
            ("{NAME} {QTH} {GRID} {COUNTRY}", "their details"),
            ("{OM}", "their nickname (field beside the call), or OM when blank"),
            ("{MYNAME} {MYQTH} {MYGRID} {MYRIG} {MYANT}", "your details"),
            ("{STX} {STXC}   <CONT_TX>", "contest: sent serial (007 / TT7); <CONT_TX> = serial + exchange"),
            ("{EXCH}", "contest: sent exchange"),
            ("{SRX} {SRXS}   <CONT_RX>", "contest: received serial / exchange"),
        ] {
            ui.label(RichText::new(v).monospace().small());
            ui.label(RichText::new(d).small().weak());
            ui.end_row();
        }
    });
    ui.add_space(6.0);
    macro_set_row(ui, s);
    ui.add_space(4.0);
    let mut remove = None;
    let mut swap = None;
    let n = s.radio.macros.len();
    // Fixed-width rows (not a Grid: a Grid keeps last frame's narrow column widths, which
    // squeezed the macro text to a few characters).
    // Capped: the window sizes itself to its contents, so an uncapped width keeps growing.
    let screen_w = ui.ctx().content_rect().width();
    let text_w = (ui.available_width() - 230.0).clamp(340.0, 520.0).min((screen_w - 480.0).max(200.0));
    let row_h = ui.spacing().interact_size.y;
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.horizontal(|ui| {
        ui.add_space(34.0);
        ui.add_sized([100.0, 14.0], egui::Label::new(RichText::new("Button").small().weak()));
        ui.label(RichText::new("Text sent").small().weak());
    });
    for (i, m) in s.radio.macros.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add_sized([28.0, row_h], egui::Label::new(if i < 12 { format!("F{}", i + 1) } else { "—".into() }));
            ui.add_sized([100.0, row_h], TextEdit::singleline(&mut m.label).hint_text("Label"));
            ui.add_sized([text_w, row_h], TextEdit::singleline(&mut m.text).font(egui::TextStyle::Monospace));
            if ui.add_enabled(i > 0, egui::Button::new("▲").small()).on_hover_text("Move up").clicked() {
                swap = Some(i - 1);
            }
            if ui.add_enabled(i + 1 < n, egui::Button::new("▼").small()).on_hover_text("Move down").clicked() {
                swap = Some(i);
            }
            // "×" rather than "✕": the default fonts on macOS have no ✕ glyph (showed as a box).
            if ui.small_button("×").on_hover_text("Remove").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = swap {
        s.radio.macros.swap(i, i + 1);
    }
    if let Some(i) = remove {
        s.radio.macros.remove(i);
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button("Add macro").clicked() {
            s.radio.macros.push(Macro { label: String::new(), text: String::new() });
        }
        if ui.button("Reload from Log4OM").on_hover_text("Replace these with the macros from Log4OM's current macro file").clicked() {
            if let Some(m) = crate::settings::macros_from_log4om() {
                s.radio.macros = m;
            }
        }
    });
    if n > 10 {
        ui.label(RichText::new("Only the first ten have F-keys; move the ones you use most to the top.").small().weak());
    }
}

/// Pick the macro set to edit, and add / duplicate / rename / delete sets.
fn macro_set_row(ui: &mut egui::Ui, s: &mut crate::settings::Settings) {
    let r = &mut s.radio;
    let rename_id = egui::Id::unique("macro_set_rename");
    ui.horizontal(|ui| {
        ui.label("Macro set");
        let mut pick = None;
        egui::ComboBox::from_id_salt("settings_macro_set").selected_text(r.active_set.as_str()).width(110.0).show_ui(ui, |ui| {
            crate::ui::tight_menu(ui);
            for name in r.set_names() {
                if ui.selectable_label(name == r.active_set, &name).clicked() {
                    pick = Some(name);
                }
            }
        });
        if let Some(name) = pick {
            r.switch_set(&name);
        }
        // Rename: edit a buffer, apply when the field is left (if the name is new and not empty).
        let mut buf: String = ui.data(|d| d.get_temp::<(String, String)>(rename_id))
            .filter(|(for_set, _)| *for_set == r.active_set)
            .map(|(_, b)| b)
            .unwrap_or_else(|| r.active_set.clone());
        let resp = ui.add(TextEdit::singleline(&mut buf).desired_width(110.0)).on_hover_text("Rename this set");
        let new = buf.trim().to_string();
        if resp.lost_focus() && !new.is_empty() && new != r.active_set && !r.set_names().contains(&new) {
            let old = r.active_set.clone();
            if let Some(set) = r.macro_sets.iter_mut().find(|x| x.name == old) {
                set.name = new.clone();
            }
            r.active_set = new.clone();
            buf = new;
        }
        ui.data_mut(|d| d.insert_temp(rename_id, (r.active_set.clone(), buf)));
        let unique = |r: &crate::settings::Radio, base: &str| {
            (1..).map(|i| if i == 1 { base.to_string() } else { format!("{base} {i}") }).find(|n| !r.set_names().contains(n)).unwrap()
        };
        if ui.button("New").on_hover_text("Add an empty set").clicked() {
            r.store_active();
            let name = unique(r, "New set");
            r.macro_sets.push(crate::settings::MacroSet { name: name.clone(), macros: Vec::new() });
            r.switch_set(&name);
        }
        if ui.button("Duplicate").on_hover_text("Copy this set").clicked() {
            r.store_active();
            let name = unique(r, &format!("{} copy", r.active_set));
            r.macro_sets.push(crate::settings::MacroSet { name: name.clone(), macros: r.macros.clone() });
            r.switch_set(&name);
        }
        if ui.add_enabled(r.macro_sets.len() > 1, egui::Button::new("Delete")).on_hover_text("Delete this set").clicked() {
            let gone = r.active_set.clone();
            r.macro_sets.retain(|x| x.name != gone);
            let first = r.macro_sets[0].clone();
            r.active_set = first.name;
            r.macros = first.macros;
        }
    });
}

fn lookups(ui: &mut egui::Ui, s: &mut crate::settings::Settings) {
    ui.heading("Lookups");
    ui.label(RichText::new("Name, QTH and grid are filled in while you type. QRZ.com is tried first, then HamQTH. Results are cached for 30 days.").weak());
    grid(ui, "lk", |ui| {
        text(ui, "QRZ.com username", &mut s.lookups.qrz_user);
        password(ui, "QRZ.com password", &mut s.lookups.qrz_password);
        text(ui, "HamQTH username", &mut s.lookups.hamqth_user);
        password(ui, "HamQTH password", &mut s.lookups.hamqth_password);
    });
}

fn digital(ui: &mut egui::Ui, s: &mut crate::settings::Settings) {
    ui.heading("Digital modes");
    ui.label(RichText::new("Logs the QSOs that WSJT-X or JTDX report. They arrive as the binary protocol or as plain ADIF (JTDX's second UDP server, port 2238 here). A multicast group (e.g. 239.0.0.1, shared with GridTracker) is optional.").weak());
    grid(ui, "dg", |ui| {
        ui.label("Listen");
        ui.checkbox(&mut s.digital.enabled, "WSJT-X / JTDX link");
        ui.end_row();
        ui.label("UDP port");
        ui.add(egui::DragValue::new(&mut s.digital.udp_port).range(1024..=65535));
        ui.end_row();
        ui.label("Logging");
        ui.checkbox(&mut s.digital.auto_log, "Log QSOs that WSJT-X/JTDX report");
        ui.end_row();
        text(ui, "Multicast group (optional)", &mut s.digital.multicast_group);
        ui.label("Multicast port");
        ui.add(egui::DragValue::new(&mut s.digital.multicast_port).range(1024..=65535));
        ui.end_row();
    });
}

fn database(ui: &mut egui::Ui, s: &mut crate::settings::Settings, test: &std::sync::Arc<std::sync::Mutex<Option<String>>>) {
    ui.heading("Database");
    ui.label(RichText::new("QuickLog always opens from a copy on this PC, so it's ready instantly. With a server log it then picks up QSOs from other clients in the background, fetching only new or changed ones.").weak());
    let d = &mut s.database;
    grid(ui, "db", |ui| {
        ui.label("Shared log");
        ui.checkbox(&mut d.server_enabled, "Sync with a MySQL / MariaDB server");
        ui.end_row();
        text(ui, "Server", &mut d.host);
        ui.label("Port");
        ui.add(egui::DragValue::new(&mut d.port).range(1..=65535));
        ui.end_row();
        text(ui, "Database name", &mut d.name);
        text(ui, "User", &mut d.user);
        password(ui, "Password", &mut d.password);
        ui.label("Check for changes every");
        ui.add(egui::DragValue::new(&mut d.sync_every_secs).range(10..=3600).suffix(" s"));
        ui.end_row();
        ui.label("Writing");
        ui.vertical(|ui| {
            ui.checkbox(&mut d.allow_writes, "Save new, edited and deleted QSOs to the server");
            ui.label(RichText::new("Off: the server is only read; QSOs you log stay on this PC until you turn this on.").small().weak());
        });
        ui.end_row();
        ui.label("Duplicates");
        ui.horizontal(|ui| {
            ui.label("same call, band and mode within");
            ui.add(egui::DragValue::new(&mut d.duplicate_window_secs).range(0..=1800).suffix(" s"));
        });
        ui.end_row();
    });
    ui.label(RichText::new("If another client (GridTracker, Log4OM...) already logged the QSO within that window, QuickLog links to it instead of writing a second copy.").small().weak());
    ui.horizontal(|ui| {
        if ui.button("Test connection").clicked() {
            let db = d.clone();
            let slot = test.clone();
            let ctx = ui.ctx().clone();
            *slot.lock().unwrap() = Some("Testing...".into());
            std::thread::spawn(move || {
                let r = crate::sync::test_connection(&db);
                *slot.lock().unwrap() = Some(r);
                ctx.request_repaint();
            });
        }
        if ui
            .button("Create empty database")
            .on_hover_text("On a server with no log yet: creates the database named above with Log4OM's tables, so Log4OM and other clients can use it too. A database that already has a log is never changed.")
            .clicked()
        {
            let db = d.clone();
            let slot = test.clone();
            let ctx = ui.ctx().clone();
            *slot.lock().unwrap() = Some("Creating...".into());
            std::thread::spawn(move || {
                let r = crate::sync::create_database(&db);
                *slot.lock().unwrap() = Some(r);
                ctx.request_repaint();
            });
        }
        if ui.button("Use Log4OM's database settings").clicked() {
            if let Some(mut l) = crate::settings::database_from_log4om() {
                l.allow_writes = d.allow_writes;
                *d = l;
            }
        }
        if let Some(r) = test.lock().unwrap().clone() {
            ui.label(r);
        }
    });
}

fn uploads(ui: &mut egui::Ui, s: &mut crate::settings::Settings, test: &std::sync::Arc<std::sync::Mutex<Option<String>>>) {
    ui.heading("Uploads");
    ui.label(RichText::new("Send your QSOs to QRZ.com and LoTW. Each QSO is marked as sent once accepted; ones a service already has count as sent.").weak());
    let u = &mut s.uploads;
    ui.add_space(4.0);
    ui.label(RichText::new("QRZ.com logbook").strong());
    grid(ui, "qrz", |ui| {
        ui.label("Upload");
        ui.checkbox(&mut u.qrz_enabled, "Send QSOs to my QRZ.com logbook");
        ui.end_row();
        password(ui, "Logbook API key", &mut u.qrz_api_key);
    });
    ui.add_space(6.0);
    ui.label(RichText::new("LoTW (via TQSL)").strong());
    grid(ui, "lotw", |ui| {
        ui.label("Upload");
        ui.checkbox(&mut u.lotw_enabled, "Sign and send QSOs to LoTW");
        ui.end_row();
        text(ui, "TQSL program", &mut u.tqsl_path);
        text(ui, "Station location", &mut u.lotw_station);
        password(ui, "Certificate password", &mut u.tqsl_password);
    });
    ui.add_space(6.0);
    ui.label(RichText::new("When").strong());
    grid(ui, "when", |ui| {
        ui.label("");
        ui.vertical(|ui| {
            ui.checkbox(&mut u.realtime, "Right after each QSO (20 s later, so quick corrections go too)");
            ui.horizontal(|ui| {
                ui.checkbox(&mut u.when_idle, "When there's been no activity for");
                ui.add(egui::DragValue::new(&mut u.idle_minutes).range(1..=240).suffix(" min"));
            });
            ui.checkbox(&mut u.on_close, "When QuickLog is closed");
        });
        ui.end_row();
        text(ui, "Only QSOs from (YYYY-MM-DD)", &mut u.from_date);
    });
    ui.label(RichText::new("QSOs before that date are left alone. QRZ.com uploads are paced at about one per second; LoTW is sent in batches at most every 5 minutes.").small().weak());
    ui.horizontal(|ui| {
        let run = |ui: &egui::Ui, f: Box<dyn FnOnce() -> String + Send>| {
            let slot = test.clone();
            let ctx = ui.ctx().clone();
            *slot.lock().unwrap() = Some("Testing...".into());
            std::thread::spawn(move || {
                let r = f();
                *slot.lock().unwrap() = Some(r);
                ctx.request_repaint();
            });
        };
        if ui.button("Test QRZ key").on_hover_text("Read-only check; nothing is uploaded").clicked() {
            let key = u.qrz_api_key.clone();
            run(ui, Box::new(move || crate::uploads::qrz_status(&key)));
        }
        if ui.button("Test TQSL").on_hover_text("Signs a dummy QSO to a local file; nothing is uploaded").clicked() {
            let cfg = u.clone();
            run(ui, Box::new(move || crate::uploads::tqsl_test(&cfg)));
        }
        if ui.button("Use Log4OM's details").clicked() {
            if let Some(l) = crate::settings::uploads_from_log4om() {
                u.qrz_api_key = l.qrz_api_key;
                u.tqsl_path = l.tqsl_path;
                u.lotw_station = l.lotw_station;
                u.tqsl_password = l.tqsl_password;
            }
        }
    });
    if let Some(r) = test.lock().unwrap().clone() {
        ui.label(r);
    }
}

fn appearance(ui: &mut egui::Ui, s: &mut crate::settings::Settings) {
    ui.heading("Appearance");
    let a = &mut s.appearance;
    let before = a.clone();
    grid(ui, "ap", |ui| {
        ui.label("Theme");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut a.theme, ThemeChoice::System, "System");
            ui.selectable_value(&mut a.theme, ThemeChoice::Light, "Light");
            ui.selectable_value(&mut a.theme, ThemeChoice::Dark, "Dark");
        });
        ui.end_row();
        ui.label("Size");
        // Drag a pending copy and commit it only on release: rescaling mid-drag
        // moves the slider out from under the mouse.
        let zid = ui.scope_id().with("zoom_pending");
        let mut z = ui.data(|d| d.get_temp::<f32>(zid)).unwrap_or(a.zoom);
        let r = ui.add(egui::Slider::new(&mut z, 0.6..=2.5).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
        if r.is_pointer_button_down_on() || r.dragged() {
            // Still held: show the new value but don't rescale the UI yet.
            ui.data_mut(|d| d.insert_temp(zid, z));
        } else {
            if (z - a.zoom).abs() > f32::EPSILON {
                a.zoom = z;
            }
            ui.data_mut(|d| d.remove::<f32>(zid));
        }
        r.on_hover_text("Applies when you let go of the mouse button");
        ui.end_row();
        ui.label("Font");
        ui.horizontal(|ui| {
            use crate::settings::FontChoice;
            for (f, name, hint) in [
                (FontChoice::Standard, "Standard", "The original QuickLog font"),
                (FontChoice::System, "System", "San Francisco on Mac, Segoe UI on Windows"),
                (FontChoice::Narrow, "Narrow", "Arial Narrow (on Windows it comes with Office)"),
                (FontChoice::Compact, "Compact", "Avenir Next Condensed on Mac, Bahnschrift on Windows"),
            ] {
                let ok = theme::font_available(f);
                let r = ui.add_enabled(ok, egui::Button::selectable(a.font == f, name));
                if r.clicked() {
                    a.font = f;
                }
                r.on_hover_text(hint).on_disabled_hover_text(format!("{hint}: not installed on this computer"));
            }
        });
        ui.end_row();
        ui.label("Font size");
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut a.font_size_delta).range(-4.0..=6.0).speed(0.1).fixed_decimals(1).suffix(" pt"));
            ui.label(RichText::new("added to every text size (0 = original, −1 = one point smaller)").small().weak());
        });
        ui.end_row();
        ui.label("Panels");
        ui.vertical(|ui| {
            ui.checkbox(&mut a.show_cw, "CW keyer");
            ui.checkbox(&mut a.show_log, "Logbook");
            ui.checkbox(&mut a.show_worked, "Worked before");
        });
        ui.end_row();
        ui.label("CW decoder");
        ui.horizontal(|ui| {
            use crate::settings::OwnText;
            ui.label("My transmitted text:");
            ui.radio_value(&mut a.cw_decoder_own, OwnText::Colour, "Show in colour");
            ui.radio_value(&mut a.cw_decoder_own, OwnText::Hide, "Hide");
        })
        .response
        .on_hover_text("The decoder also copies what you send. This is what it does with text decoded while you transmit.");
        ui.end_row();
        ui.label("");
        ui.horizontal(|ui| {
            use crate::settings::CwReading;
            ui.label("Reading:");
            ui.radio_value(&mut a.cw_decoder_reading, CwReading::Combined, "Combined")
                .on_hover_text("Both decoders, letter by letter: where they differ, the neural network's letter if it was sure of it, else the classic decoder's (shown as a guess). Fewest errors on recorded signals.");
            ui.radio_value(&mut a.cw_decoder_reading, CwReading::Classic, "Classic")
                .on_hover_text("The classic decoder alone: follows keying and timing, shows each letter as soon as it ends.");
            ui.radio_value(&mut a.cw_decoder_reading, CwReading::Neural, "Neural")
                .on_hover_text("The neural network alone: reads whole words, a couple of seconds behind the signal.");
        })
        .response
        .on_hover_text("Which decoder's reading is shown. Both read by a dictionary of QSO words and the Super Check Partial callsigns, and learn calls repeated in the QSO.");
        ui.end_row();
        ui.label("");
        ui.horizontal(|ui| {
            ui.label("Hand-sent spacing:");
            ui.radio_value(&mut a.cw_decoder_hand_sent, true, "On");
            ui.radio_value(&mut a.cw_decoder_hand_sent, false, "Off");
        })
        .response
        .on_hover_text("For slow, hand-sent code: a pause inside a known word or call (HS0 EDP) may be the sender's, not a word gap. Off reads well-spaced code a little better. Neural and combined readings.");
        ui.end_row();
        ui.label("");
        ui.horizontal(|ui| {
            ui.label("Neural guesses below:");
            let mut pct = (a.cw_decoder_dim * 100.0).round() as i32;
            if ui.add(egui::Slider::new(&mut pct, 10..=95).suffix("%")).changed() {
                a.cw_decoder_dim = pct as f32 / 100.0;
            }
        })
        .response
        .on_hover_text("Neural reading: letters the network was less sure of than this (or that only the dictionary supplied) are shown in amber as guesses. Higher shows more letters as guesses; the ones it marks are much more often wrong.");
        ui.end_row();
        ui.label("");
        ui.horizontal(|ui| {
            ui.label("Guess lost dits/dahs:");
            ui.radio_value(&mut a.cw_decoder_guess, true, "On");
            ui.radio_value(&mut a.cw_decoder_guess, false, "Off");
        })
        .response
        .on_hover_text("In a fade a dit or dah can be lost: Q (--.-) heard as M T. The decoder guesses where one went missing, keeps the guess only where it makes a known word, call or Q-code (MTSO becomes QSO), and shows those letters in amber.");
        ui.end_row();
        ui.label("");
        ui.horizontal(|ui| {
            ui.label("Correct garbled words:");
            ui.radio_value(&mut a.cw_decoder_correct, true, "On");
            ui.radio_value(&mut a.cw_decoder_correct, false, "Off");
        })
        .response
        .on_hover_text("A garbled word is corrected from where it stands in the over: GQ KQ DE at the start of an over becomes CQ CQ DE, a call sent twice is made the same. Names and places are left alone. Corrected words are amber; hover one to see what was heard.");
        ui.end_row();
    });
    ui.label(RichText::new("Size is on top of your display's own scaling, so it looks right on 4K, HD and laptop screens.").small().weak());
    if *a != before {
        theme::apply(ui.ctx(), a);
    }
}

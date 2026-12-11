//! The single main window: top bar, entry + CW, log, worked-before and digital side panel.

pub mod cw;
pub mod cwrx;
pub mod dialogs;
pub mod entry;
pub mod log_table;
pub mod settings_ui;
pub mod sstv;
pub mod sstv_send;
pub mod worked;

use crate::app::App;
use crate::settings::ThemeChoice;
use crate::theme;
use egui::{Align, Color32, Layout, RichText};

pub fn draw(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let narrow = ui.available_width() < 980.0;

    // Slim menu line: just enough for the text (it follows the font size setting).
    let slim = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, 1));
    egui::Panel::top("top").frame(slim).show(ui, |ui| top_bar(app, ui));
    egui::Panel::bottom("status").show(ui, |ui| status_bar(app, ui));

    // On a small window the side panel would squeeze the entry form, so it steps aside
    // below 900 px (the View menu choices are kept for when the window is wider).
    let total_w = ui.available_width();
    let show_side = app.settings.appearance.show_worked && total_w >= 900.0;
    if show_side {
        egui::Panel::right("side")
            .resizable(true)
            .default_size(if narrow { 280.0 } else { 420.0 })
            .size_range(220.0..=(total_w * 0.4).max(240.0))
            .show(ui, |ui| worked::panel(app, ui));
    }

    // No bottom margin: the logbook's column lines run down to the status bar's border.
    let central = egui::Frame::central_panel(ui.style()).inner_margin(egui::Margin { left: 8, right: 8, top: 8, bottom: 0 });
    egui::CentralPanel::default().frame(central).show(ui, |ui| {
        entry::card(app, ui);
        if app.settings.appearance.show_cw {
            ui.add_space(6.0);
            cw::bar(app, ui);
        }
        if app.settings.appearance.show_cw_decoder {
            ui.add_space(6.0);
            cwrx::panel(app, ui);
        }
        if app.settings.appearance.show_log {
            ui.add_space(8.0);
            log_table::table(app, ui);
        }
    });

    cw::type_window(app, &ctx);
    sstv::window(app, &ctx);
    dialogs::show(app, &ctx);
    settings_ui::window(app, &ctx);
    about_window(app, &ctx);
    toasts(app, &ctx);
}

/// Help > About: version, build stamp and platform, with a button to copy them for a bug report.
fn about_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_about {
        return;
    }
    use crate::version;
    let mut open = true;
    egui::Window::new("About QuickLog")
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_max_width(340.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new("QuickLog").heading().strong().color(theme::ACCENT));
                ui.label(RichText::new(version::VERSION).heading());
            });
            ui.label("A fast amateur radio logbook for Mac and PC: logging, rig control over TCI, CW keying and decoding, SSTV, contests and uploads.");
            ui.add_space(4.0);
            egui::Grid::new("about_grid").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                ui.label(RichText::new("Version").weak());
                ui.label(version::VERSION);
                ui.end_row();
                ui.label(RichText::new("Commit").weak());
                let commit = if version::COMMIT_DATE.is_empty() { version::COMMIT.to_string() } else { format!("{} ({})", version::COMMIT, version::COMMIT_DATE) };
                ui.label(RichText::new(commit).monospace())
                    .on_hover_text("A \"+\" after the hash means the build had changes not yet committed");
                ui.end_row();
                ui.label(RichText::new("Built").weak());
                ui.label(version::BUILD_DATE);
                ui.end_row();
                ui.label(RichText::new("Platform").weak());
                ui.label(version::platform());
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Copy").on_hover_text("Copy the version line, for a bug report").clicked() {
                    ui.ctx().copy_text(version::summary());
                }
                if ui.button("Close").clicked() {
                    app.show_about = false;
                }
            });
        });
    if !open {
        app.show_about = false;
    }
}

/// Close the Settings window, dropping unsaved changes, as its own close button does.
/// Called when Settings is chosen again or another top menu is opened.
fn close_settings(app: &mut App, ctx: &egui::Context) {
    if app.draft.take().is_some() {
        theme::apply(ctx, &app.settings.appearance);
    }
}

fn top_bar(app: &mut App, ui: &mut egui::Ui) {
    egui::MenuBar::new().ui(ui, |ui| {
        ui.label(RichText::new("QuickLog").strong().color(theme::ACCENT));
        bar_separator(ui, 1.0);
        ui.menu_button("Log", |ui| {
            tight_menu(ui);
            close_settings(app, ui.ctx());
            if ui.button("Import ADIF…").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("ADIF", &["adi", "adif"]).pick_file() {
                    app.import_adif(p);
                }
                ui.close();
            }
            if ui.button("Export ADIF…").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("ADIF", &["adi"]).set_file_name("quicklog.adi").save_file() {
                    app.export_adif(p);
                }
                ui.close();
            }
            ui.separator();
            let cid = app.settings.contest.contest_id.trim().to_string();
            let label = if cid.is_empty() { "Export contest log… (choose a contest first)".to_string() } else { format!("Export contest log for submission ({cid}, Cabrillo)…") };
            if ui.add_enabled(!cid.is_empty(), egui::Button::new(label)).on_hover_text("Cabrillo file for the contest robot").clicked() {
                app.export_contest();
                ui.close();
            }
            ui.separator();
            if ui.button("Import from Log4OM (read-only)").clicked() {
                app.start_log4om_import();
                ui.close();
            }
        });
        ui.menu_button("View", |ui| {
            tight_menu(ui);
            close_settings(app, ui.ctx());
            let a = &mut app.settings.appearance;
            ui.checkbox(&mut a.show_cw, "CW keyer");
            ui.checkbox(&mut a.show_cw_decoder, "CW decoder").on_hover_text("Decode CW from the radio's I/Q stream (receive only)");
            ui.checkbox(&mut a.show_sstv, "SSTV window").on_hover_text("Receive SSTV pictures from the radio's audio (receive only)");
            ui.checkbox(&mut a.show_log, "Logbook");
            ui.checkbox(&mut a.show_worked, "Worked before");
            ui.separator();
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("Theme");
                changed |= ui.selectable_value(&mut a.theme, ThemeChoice::System, "System").changed();
                changed |= ui.selectable_value(&mut a.theme, ThemeChoice::Light, "Light").changed();
                changed |= ui.selectable_value(&mut a.theme, ThemeChoice::Dark, "Dark").changed();
            });
            ui.horizontal(|ui| {
                ui.label("Size");
                if ui.button("−").clicked() {
                    a.zoom = (a.zoom - 0.1).max(0.6);
                    changed = true;
                }
                ui.label(format!("{:.0}%", a.zoom * 100.0));
                if ui.button("+").clicked() {
                    a.zoom = (a.zoom + 0.1).min(2.5);
                    changed = true;
                }
            });
            if changed {
                let a = a.clone();
                theme::apply(ui.ctx(), &a);
            }
            ui.separator();
            ui.checkbox(&mut app.settings.contest.enabled, "Contest mode");
        });
        if ui.button("Settings").clicked() {
            if app.draft.is_some() {
                // Already open: close it, as its own close button does.
                close_settings(app, ui.ctx());
            } else {
                app.draft = Some((app.settings.clone(), crate::app::SettingsPage::Station));
            }
        }
        ui.menu_button("Help", |ui| {
            tight_menu(ui);
            close_settings(app, ui.ctx());
            if ui.button("About QuickLog").clicked() {
                app.show_about = true;
                ui.close();
            }
        });

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let now = chrono::Utc::now();
            ui.label(RichText::new(now.format("%H:%M:%S UTC").to_string()).monospace().strong());
            ui.label(RichText::new(now.format("%a %d %b").to_string()).weak());
            bar_separator(ui, 1.0);
            // Local time for reference; everything logged stays UTC.
            let local = chrono::Local::now();
            ui.label(RichText::new(local.format("%H:%M").to_string()).monospace()).on_hover_text(format!("Local time ({}). The log always uses UTC.", local.format("UTC%:z, %a %d %b")));
            ui.label(RichText::new("local").small().weak());
            bar_separator(ui, 1.0);
            radio_chip(app, ui);
        });
    });
}

/// Closer line spacing inside an opened drop-down menu or list than in the rest of the app.
pub(crate) fn tight_menu(ui: &mut egui::Ui) {
    let s = ui.spacing_mut();
    s.item_spacing.y = 1.0;
    s.button_padding.y = 2.0;
    s.interact_size.y = (s.interact_size.y - 4.0).max(16.0);
}

fn radio_chip(app: &mut App, ui: &mut egui::Ui) {
    let r = app.radio.clone();
    let (dot, tip) = if r.connected {
        (Color32::from_rgb(0x3c, 0xc4, 0x7c), r.status.clone())
    } else if app.settings.radio.tci_enabled {
        (Color32::from_rgb(0xd0, 0x30, 0x30), r.status.clone())
    } else {
        (Color32::GRAY, "Radio link off".into())
    };
    // While the radio is connected every readout keeps its place (the TX badge and the
    // S-meter too when they have nothing to show), so nothing shifts as they change.
    if r.connected || r.ptt {
        ui.add_visible(r.ptt, tx_label());
    }
    if r.connected {
        let meter = ui.add_visible(r.smeter_dbm.is_some(), s_meter_label(r.smeter_dbm.unwrap_or(-127.0)));
        if let Some(dbm) = r.smeter_dbm {
            meter.on_hover_text(format!("{dbm:.1} dBm"));
        }
        ui.add(mode_label(&r.mode));
        let hz = app.tune_target.filter(|(_, t)| t.elapsed().as_millis() < 600).map(|(f, _)| f).unwrap_or(r.vfo_a_hz);
        tune_display(app, ui, hz);
    }
    if !r.connected && app.settings.radio.tci_enabled {
        ui.label(RichText::new(" RADIO OFFLINE ").strong().color(Color32::WHITE).background_color(dot));
    }
    let resp = ui.label(RichText::new("●").color(dot).size(body_size(ui) + 2.0));
    resp.on_hover_text(tip);
}

/// The body text size (follows the font size setting).
fn body_size(ui: &egui::Ui) -> f32 {
    ui.style().text_styles.get(&egui::TextStyle::Body).map_or(14.0, |f| f.size)
}

/// The radio frequency as digits; scrolling the mouse wheel over a digit tunes the
/// radio by that digit's place value (1 MHz ... 1 Hz).
fn tune_display(app: &mut App, ui: &mut egui::Ui, hz: u64) {
    let khz = hz / 1000;
    // Padded to the width of 1296.000.000, so a band change doesn't move anything.
    let text = format!("{:>12}", format!("{}.{:03}.{:03}", khz / 1000, khz % 1000, hz % 1000));
    let resp = ui.add(freq_label(&text, body_size(ui)));
    let Some(pos) = resp.hover_pos() else { return };
    let n = text.chars().count();
    let cw = resp.rect.width() / n as f32;
    let idx = (((pos.x - resp.rect.left()) / cw).floor() as usize).min(n - 1);
    let chars: Vec<char> = text.chars().collect();
    if !chars[idx].is_ascii_digit() {
        return;
    }
    // place value = digits to the right of this one
    let k = chars[idx + 1..].iter().filter(|c| c.is_ascii_digit()).count() as u32;
    let step = 10u64.pow(k);
    // highlight the digit under the pointer
    let r = egui::Rect::from_min_size(egui::pos2(resp.rect.left() + idx as f32 * cw, resp.rect.top()), egui::vec2(cw, resp.rect.height()));
    ui.painter().rect_stroke(r, 2.0, egui::Stroke::new(1.0, crate::theme::ACCENT), egui::StrokeKind::Outside);
    let label = match step {
        s if s >= 1_000_000 => format!("{} MHz", s / 1_000_000),
        s if s >= 1000 => format!("{} kHz", s / 1000),
        s => format!("{s} Hz"),
    };
    resp.on_hover_text(format!("Scroll to tune in {label} steps{}", if step >= 100 { " (snaps to the step)" } else { "" }));
    let notches: f32 = ui.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::MouseWheel { delta, .. } => Some(delta.y.signum()),
                _ => None,
            })
            .sum()
    });
    if notches != 0.0 {
        app.tune(step_freq(hz, step, notches as i64));
    }
}

/// One scroll step on a digit. Digits of 100 Hz and up snap to their grid
/// (7.025.750 + 1 kHz -> 7.026.000); the 10 Hz and 1 Hz digits move freely.
pub fn step_freq(hz: u64, step: u64, notches: i64) -> u64 {
    let hz = hz as i64;
    let step = step as i64;
    let new = if step >= 100 {
        if notches > 0 {
            (hz.div_euclid(step) + notches) * step
        } else {
            // ceil to the grid, then step down
            ((hz + step - 1).div_euclid(step) + notches) * step
        }
    } else {
        hz + notches * step
    };
    new.clamp(10_000, 2_000_000_000) as u64
}

#[cfg(test)]
mod tune_tests {
    use super::step_freq;
    #[test]
    fn steps() {
        assert_eq!(step_freq(7_025_750, 1_000, 1), 7_026_000);
        assert_eq!(step_freq(7_025_750, 1_000, -1), 7_025_000);
        assert_eq!(step_freq(7_026_000, 1_000, -1), 7_025_000);
        assert_eq!(step_freq(7_025_750, 100, 1), 7_025_800);
        assert_eq!(step_freq(7_025_755, 10, 1), 7_025_765);
        assert_eq!(step_freq(7_025_755, 10, -2), 7_025_735);
        assert_eq!(step_freq(7_025_755, 1, 3), 7_025_758);
        assert_eq!(step_freq(14_074_000, 1_000_000, 1), 15_000_000);
    }
}

/// The S-meter reading at a fixed width (S0 … S9+60), so it never shifts its neighbours.
/// Left-aligned: in a right-to-left layout egui would otherwise trim the padding.
fn s_meter_label(dbm: f32) -> egui::Label {
    egui::Label::new(RichText::new(format!("{:<5}", s_units(dbm))).monospace().weak()).halign(Align::LEFT)
}

fn freq_label(text: &str, body: f32) -> egui::Label {
    let font = egui::FontId::monospace(body + 3.0);
    egui::Label::new(RichText::new(text).font(font).strong()).halign(Align::LEFT).sense(egui::Sense::hover())
}

/// The radio mode at a fixed width (CW … DIGU), like [`s_meter_label`].
fn mode_label(mode: &str) -> egui::Label {
    egui::Label::new(RichText::new(format!("{mode:<4}")).monospace().strong()).halign(Align::LEFT)
}

fn tx_label() -> egui::Label {
    egui::Label::new(RichText::new(" TX ").strong().color(Color32::WHITE).background_color(Color32::from_rgb(0xd0, 0x30, 0x30)))
}

/// S-meter reading from dBm (S9 = -73 dBm, 6 dB per S unit).
pub fn s_units(dbm: f32) -> String {
    if dbm >= -73.0 {
        format!("S9+{:.0}", dbm + 73.0)
    } else {
        format!("S{}", (((dbm + 127.0) / 6.0).round() as i32).clamp(0, 9))
    }
}

pub fn fmt_freq(hz: u64) -> String {
    let khz = hz / 1000;
    format!("{}.{:03}.{:02}", khz / 1000, khz % 1000, (hz % 1000) / 10)
}

/// Receiver dropdown (RX1, RX2, ... as many as the radio has) for a stream taken from
/// one receiver; the list shows each one's VFO A and mode. Choosing only changes which
/// receiver's stream QuickLog asks for: nothing is set on the radio.
pub(crate) fn rx_combo(ui: &mut egui::Ui, id: &str, radio: &radio::RadioState, sel: &mut u32, width: f32) -> egui::Response {
    let count = radio.receivers();
    // Before the radio has said how many it has, the saved choice stands.
    let cur = if radio.trx_count == 0 || *sel < count { *sel } else { 0 };
    let info = |n: u32| -> (u64, String) {
        if n == 0 {
            (radio.vfo_a_hz, radio.mode.clone())
        } else {
            radio.receiver(n).map(|r| (r.vfo_a_hz, r.mode.clone())).unwrap_or_default()
        }
    };
    let text = format!("RX{}", cur + 1);
    let mut picked = cur;
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .width(width)
        .show_ui(ui, |ui| {
            tight_menu(ui);
            for n in 0..count.max(cur + 1) {
                let (hz, mode) = info(n);
                let mut item = format!("RX{}", n + 1);
                if hz > 0 {
                    item += &format!("  {}  {mode}", fmt_freq(hz));
                }
                if radio.rx_off(n) {
                    item += "  (off)";
                }
                ui.selectable_value(&mut picked, n, item);
            }
        })
        .response;
    if picked != cur {
        *sel = picked;
    }
    r
}

/// Vertical separator for the top and status bars: runs through the bar's inner
/// margin (`margin` px) so it meets the bar's border.
pub(crate) fn bar_separator(ui: &mut egui::Ui, margin: f32) {
    ui.add(egui::Separator::default().vertical().shrink(-(margin + 1.0)));
}

fn status_bar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        if let Some(b) = &app.busy {
            ui.spinner();
            ui.label(b);
        } else {
            ui.label(format!("{} QSOs", app.log.len()));
            bar_separator(ui, 2.0);
            ui.label(format!("{} DXCC worked, {} confirmed", app.worked.entity_count(), app.worked.confirmed_entity_count()));
        }
        bar_separator(ui, 2.0);
        let sync = app.sync_status.clone();
        if app.server_offline {
            ui.label(RichText::new(" SERVER OFFLINE ").strong().color(Color32::WHITE).background_color(Color32::from_rgb(0xd0, 0x30, 0x30)))
                .on_hover_text("Working from the copy on this PC. Everything you log is kept and sent when the server is back.");
        }
        ui.label(RichText::new(sync).weak()).on_hover_text(if app.settings.database.allow_writes {
            "Shared server log (read and write)"
        } else {
            "Shared server log is read-only: new QSOs stay on this PC until writing is allowed in Settings > Database"
        });
        if !app.upload_status.is_empty() {
            bar_separator(ui, 2.0);
            ui.label(RichText::new(&app.upload_status).weak()).on_hover_text("LoTW / QRZ.com uploads");
        }
        bar_separator(ui, 2.0);
        ui.label(RichText::new(&app.radio.status).weak()).on_hover_text("Radio (TCI)");
        bar_separator(ui, 2.0);
        // Which digital programs (JTDX, WSJT-X...) are connected.
        let clients = app.digital_connected();
        if let Some(e) = &app.wsjtx_error {
            ui.label(RichText::new(e).weak());
        } else if app.wsjtx.is_none() {
            ui.label(RichText::new("Digital link off").weak());
        } else if clients.is_empty() {
            ui.label(RichText::new("No WSJT-X/JTDX connected").weak())
                .on_hover_text(format!("Listening on UDP {}", app.settings.digital.udp_port));
        } else {
            let detail = app.wsjtx_status.as_ref().filter(|s| clients.contains(&s.id)).map(|s| format!(" {} {}", s.mode, fmt_freq(s.dial_hz))).unwrap_or_default();
            ui.label(RichText::new(format!("\u{25cf} {}{detail}", clients.join(", "))).color(Color32::from_rgb(0x3c, 0xb3, 0x71)))
                .on_hover_text("Connected; QSOs it logs are saved here automatically");
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(t) = app.ready_in {
                ui.label(RichText::new(format!("ready in {} ms", t.as_millis())).weak().small());
            }
        });
    });
}

fn toasts(app: &mut App, ctx: &egui::Context) {
    if app.toasts.is_empty() {
        return;
    }
    egui::Area::new(egui::Id::unique("toasts"))
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            for (t, _) in app.toasts.iter().rev().take(4) {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label(t);
                });
            }
        });
}

/// A titled card with the app's look.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::group(ui.style())
        .fill(ui.visuals().window_fill)
        .corner_radius(10)
        .inner_margin(egui::Margin { left: 12, right: 12, top: 6, bottom: 6 })
        .show(ui, add)
        .inner
}

#[cfg(test)]
mod fixed_width_tests {
    use super::*;

    /// All of the readouts, each drawn in a right-to-left layout like the top bar's, are equally wide.
    fn same_width(draws: &[&dyn Fn(&mut egui::Ui) -> egui::Response]) {
        let ctx = egui::Context::default();
        let mut widths = Vec::new();
        for draw in draws {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| widths.push(draw(ui).rect.width()));
            });
            out.textures_delta.clear();
        }
        assert!(widths.iter().all(|w| *w > 0.0 && (w - widths[0]).abs() < 0.01), "{widths:?}");
    }

    #[test]
    fn s_meter() {
        same_width(&[-140.0, -87.5, -73.0, -70.0, -53.0, -13.0].map(|dbm| move |ui: &mut egui::Ui| ui.add(s_meter_label(dbm))).each_ref().map(|f| f as &dyn Fn(&mut egui::Ui) -> egui::Response));
        // No reading yet: the place is kept.
        same_width(&[&|ui| ui.add(s_meter_label(-87.5)), &|ui| ui.add_visible(false, s_meter_label(-127.0))]);
    }

    #[test]
    fn mode() {
        same_width(&["", "CW", "AM", "FM", "USB", "LSB", "SAM", "NFM", "DIGU", "DIGL", "SPEC"].map(|m| move |ui: &mut egui::Ui| ui.add(mode_label(m))).each_ref().map(|f| f as &dyn Fn(&mut egui::Ui) -> egui::Response));
    }

    #[test]
    fn frequency() {
        let pad = |s: &str| format!("{s:>12}");
        same_width(&["1.840.000", "14.074.000", "144.300.000", "1296.000.000"].map(|f| move |ui: &mut egui::Ui| ui.add(freq_label(&pad(f), 14.0))).each_ref().map(|f| f as &dyn Fn(&mut egui::Ui) -> egui::Response));
    }

    #[test]
    fn tx_badge() {
        same_width(&[&|ui| ui.add_visible(true, tx_label()), &|ui| ui.add_visible(false, tx_label())]);
    }
}

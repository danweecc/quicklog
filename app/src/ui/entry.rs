//! QSO entry card.

use crate::app::App;
use crate::theme;
use egui::{Color32, Id, RichText, TextEdit};

/// Entry fields in Tab order.
pub const FIELDS: [&str; 11] = ["e_call", "e_rsts", "e_rstr", "e_name", "e_nick", "e_qth", "e_grid", "e_comment", "e_srx", "e_srxs", "e_freq"];
pub const MODES: &[&str] = &["CW", "USB", "LSB", "SSB", "FT8", "FT4", "RTTY", "AM", "FM", "PSK31", "JS8", "Q65", "SSTV"];

/// A label-over-field block with a known size. In a wrapping row the whole block moves
/// to the next line instead of being squeezed and cropped.
pub fn block<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // Label sits close to its field: 1 px instead of the normal item spacing.
    let h = ui.text_style_height(&egui::TextStyle::Small) + ui.spacing().interact_size.y + 1.0 + 6.0;
    ui.allocate_ui_with_layout(egui::vec2(width, h), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        add(ui)
    })
    .inner
}

fn field(ui: &mut egui::Ui, id: &str, label: &str, value: &mut String, width: f32) -> egui::Response {
    block(ui, width + 4.0, |ui| {
        ui.label(RichText::new(label).small().weak());
        ui.add(TextEdit::singleline(value).id(Id::unique(id)).desired_width(width).lock_focus(true))
    })
}

pub fn card(app: &mut App, ui: &mut egui::Ui) {
    let dark = ui.visuals().dark_mode;
    super::card(ui, |ui| {
        ui.set_width(ui.available_width());
        // Row 1: callsign + what it would be worth (wraps on narrow windows)
        ui.horizontal_wrapped(|ui| {
            // Room for the country + zone lines from the start, so the form doesn't
            // grow when a country is identified.
            let info_h = ui.text_style_height(&egui::TextStyle::Heading) + ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
            let before = app.entry.call.clone();
            let resp = ui.add(
                TextEdit::singleline(&mut app.entry.call)
                    .id(Id::unique("e_call"))
                    .lock_focus(true)
                    .hint_text(RichText::new("Callsign").font(egui::FontId::monospace(25.0)))
                    .font(egui::FontId::monospace(25.0))
                    .desired_width(230.0)
                    .char_limit(20),
            );
            ui.allocate_space(egui::vec2(0.0, info_h));
            if app.entry.focus_call {
                resp.request_focus();
                app.entry.focus_call = false;
            }
            if app.entry.call != before {
                app.entry.call = app.entry.call.to_ascii_uppercase();
                app.on_call_changed();
            }
            let call = app.entry.call.trim().to_string();
            if call.len() >= 3 {
                let need = app.need_for(&call, app.entry.entity.as_ref(), &app.entry.band, &app.entry.mode);
                let label = need.label();
                let contest_on = app.settings.contest.enabled && !app.settings.contest.contest_id.trim().is_empty();
                if contest_on && app.contest_dupe() {
                    ui.label(RichText::new(" DUPE ").strong().color(Color32::WHITE).background_color(Color32::from_rgb(0xd0, 0x30, 0x30)))
                        .on_hover_text("Already logged in this contest on this band and mode");
                } else if contest_on && matches!(need, logcore::worked::Need::Dupe | logcore::worked::Need::NewCall | logcore::worked::Need::Unconfirmed) {
                    // Worked before outside the contest doesn't matter here.
                    ui.label(RichText::new(" OK ").strong().color(Color32::WHITE).background_color(Color32::from_rgb(0x1f, 0x8f, 0x5a)))
                        .on_hover_text("Not yet worked in this contest on this band and mode");
                } else if !label.is_empty() {
                    ui.label(
                        RichText::new(format!(" {label} "))
                            .strong()
                            .color(Color32::WHITE)
                            .background_color(theme::need_color(need, dark)),
                    );
                }
                ui.vertical(|ui| {
                    if let Some(e) = &app.entry.entity {
                        ui.label(RichText::new(&e.name).heading());
                        let mut s = format!("{} · CQ {} · ITU {} · DXCC {}", e.cont, e.cqz, e.ituz, e.dxcc);
                        let me = logcore::grid::to_latlon(&app.settings.station.grid);
                        let them = logcore::grid::to_latlon(&app.entry.grid).or(Some((e.lat, e.lon)));
                        if let (Some(a), Some(b)) = (me, them) {
                            let (d, brg) = logcore::grid::distance_bearing(a, b);
                            s.push_str(&format!(" · {:.0} km · {:.0}°", d, brg));
                        }
                        ui.label(RichText::new(s).weak());
                    } else {
                        ui.label(RichText::new("Unknown prefix").weak());
                    }
                });
            }
        });
        // Super Check Partial (contest mode)
        if app.settings.contest.enabled && app.settings.contest.super_check {
            scp_row(app, ui);
        }
        ui.add_space(4.0);
        // Row 2: exchange
        let w = ui.available_width();
        let wide = w > 790.0;
        // Wide: one row that never wraps, so Comment can take the rest of it. Narrow:
        // wrap, and Comment gets its own row below.
        let row2 = |ui: &mut egui::Ui| {
            let ph = App::default_rst(&app.entry.mode);
            if app.entry.rst_sent.is_empty() && app.entry.rst_rcvd.is_empty() {
                // show the default as hint via placeholder text
            }
            block(ui, 62.0, |ui| {
                ui.label(RichText::new(if ph.len() == 2 { "RS sent" } else if ph.starts_with('-') { "dB sent" } else { "RST sent" }).small().weak());
                ui.add(TextEdit::singleline(&mut app.entry.rst_sent).id(Id::unique("e_rsts")).lock_focus(true).hint_text(ph).desired_width(54.0));
            });
            block(ui, 62.0, |ui| {
                ui.label(RichText::new(if ph.len() == 2 { "RS rcvd" } else if ph.starts_with('-') { "dB rcvd" } else { "RST rcvd" }).small().weak());
                ui.add(TextEdit::singleline(&mut app.entry.rst_rcvd).id(Id::unique("e_rstr")).lock_focus(true).hint_text(ph).desired_width(54.0));
            });
            field(ui, "e_name", "Name", &mut app.entry.name, if wide { 130.0 } else { 110.0 });
            field(ui, "e_nick", "Nickname", &mut app.entry.nick, 90.0)
                .on_hover_text("{OM} in CW macros sends this, or \"OM\" when blank. Filled from the looked-up first name unless you type one.");
            field(ui, "e_qth", "QTH", &mut app.entry.qth, if wide { 140.0 } else { 110.0 });
            field(ui, "e_grid", "Grid", &mut app.entry.grid, 70.0);
            if wide {
                // Flush with the right edge (field() adds 4 px of slack, which would leave a gap).
                block(ui, ui.available_width().max(140.0), |ui| {
                    ui.label(RichText::new("Comment").small().weak());
                    ui.add(TextEdit::singleline(&mut app.entry.comment).id(Id::unique("e_comment")).desired_width(ui.available_width()).lock_focus(true));
                });
            }
        };
        if wide {
            ui.horizontal(row2);
        } else {
            ui.horizontal_wrapped(row2);
        }
        if !wide {
            // Narrow window: comment gets its own full-width row.
            field(ui, "e_comment", "Comment", &mut app.entry.comment, (w - 20.0).max(160.0));
        }
        ui.add_space(4.0);
        // Contest row: serials and exchanges
        if app.settings.contest.enabled {
            app.settings.contest.ended = false;
            contest_row(app, ui);
            ui.add_space(4.0);
        } else if !app.settings.contest.contest_id.trim().is_empty() && !app.settings.contest.ended {
            // Contest paused: normal logging, with a one-click way back or an end.
            let c = &app.settings.contest;
            let name = crate::contests::find(&c.contest_id).map(|p| p.name.to_string()).unwrap_or_else(|| c.contest_id.clone());
            let next = if c.use_serial { format!(", next # {}", c.next_serial) } else { String::new() };
            let mut resume = false;
            let mut end = false;
            let confirm_id = Id::unique("confirm_end_contest");
            let mut confirming = ui.ctx().data(|d| d.get_temp::<bool>(confirm_id)).unwrap_or(false);
            ui.horizontal(|ui| {
                if confirming {
                    ui.label(RichText::new(format!("End {name}? Its QSOs stay in the log and can still be exported.")).small());
                    end = ui.small_button("End contest").clicked();
                    if ui.small_button("Cancel").clicked() {
                        confirming = false;
                    }
                } else {
                    ui.label(RichText::new(format!("Contest paused: {name}{next}. QSOs now are logged normally, not in the contest.")).small().weak());
                    resume = ui.small_button("Resume contest").clicked();
                    confirming = ui.small_button("End contest").on_hover_text("Finish this contest: the paused bar goes away").clicked();
                }
            });
            if end {
                confirming = false;
            }
            ui.ctx().data_mut(|d| d.insert_temp(confirm_id, confirming));
            if resume {
                app.settings.contest.enabled = true;
                let _ = app.settings.save();
            }
            if end {
                app.settings.contest.ended = true;
                let _ = app.settings.save();
                app.toast("Contest ended");
            }
            ui.add_space(4.0);
        }
        // Radio link down: say so plainly, right where it matters.
        if app.settings.radio.tci_enabled && !app.radio.connected {
            let amber = egui::Color32::from_rgb(0xd0, 0x30, 0x30);
            egui::Frame::new()
                .fill(amber)
                .stroke(egui::Stroke::new(1.0, amber))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width()); // full width, like the cards
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("\u{26a0} RADIO NOT CONNECTED").strong().color(egui::Color32::WHITE));
                        ui.label(RichText::new("Frequency, band and mode below are NOT live. Check them before logging.").color(egui::Color32::WHITE));
                        let mut retry = false;
                        if ui.small_button("Retry now").clicked() {
                            retry = true;
                        }
                        ui.label(RichText::new(&app.radio.status).small().color(egui::Color32::from_rgb(0xff, 0xdd, 0xdd)));
                        if retry {
                            app.retry_radio();
                        }
                    });
                });
            ui.add_space(4.0);
        }
        // Row 3: band / mode / freq / actions
        let live = app.radio_live();
        let flag = app.settings.radio.tci_enabled && !live;
        let amber = egui::Color32::from_rgb(0xd0, 0x30, 0x30);
        ui.horizontal_wrapped(|ui| {
            let normal_visuals = ui.visuals().clone();
            if flag {
                // Outline the hand-entered fields in red.
                let v = &mut ui.visuals_mut().widgets;
                v.inactive.bg_stroke = egui::Stroke::new(1.5, amber);
                v.hovered.bg_stroke = egui::Stroke::new(1.5, amber);
                v.inactive.weak_bg_fill = amber.gamma_multiply(0.35);
                v.inactive.bg_fill = amber.gamma_multiply(0.35);
                ui.visuals_mut().extreme_bg_color = amber.gamma_multiply(0.25);
            }
            let mut manual = false;
            // Band comes from the frequency; shown, not edited.
            let mut band = app.entry.band.clone();
            ui.add(TextEdit::singleline(&mut band).interactive(false).hint_text("band").desired_width(50.0))
                .on_hover_text("Band, from the frequency");
            egui::ComboBox::from_id_salt("e_mode")
                .selected_text(&app.entry.mode)
                .width(70.0)
                .show_ui(ui, |ui| {
                    crate::ui::tight_menu(ui);
                    for m in MODES {
                        manual |= ui.selectable_value(&mut app.entry.mode, m.to_string(), *m).changed();
                    }
                });
            let fr = ui
                .add(TextEdit::singleline(&mut app.entry.freq_khz).id(Id::unique("e_freq")).lock_focus(true).hint_text("kHz").desired_width(90.0))
                .on_hover_text("Transmit frequency (kHz)");
            if fr.changed() {
                manual = true;
                app.entry.band = app.entry.freq_khz.trim().parse::<f64>().ok().and_then(logcore::band::band_for_khz).unwrap_or("").into();
            }
            // Split: show where we listen as well as where we transmit.
            if !app.entry.freq_rx_khz.is_empty() || app.radio.is_split() && app.radio.connected {
                ui.label(RichText::new("SPLIT").strong().color(egui::Color32::WHITE).background_color(crate::theme::ACCENT));
                ui.label(RichText::new("RX").small().weak());
                ui.add(TextEdit::singleline(&mut app.entry.freq_rx_khz).hint_text("RX kHz").desired_width(90.0)).on_hover_text("Receive frequency (kHz), logged as FREQ_RX");
            }
            // Only the band/mode/frequency fields are flagged, not the buttons.
            *ui.visuals_mut() = normal_visuals;
            if manual {
                app.entry.manual = true;
            }
            if flag && app.entry.freq_khz.trim().is_empty() {
                ui.label(RichText::new("enter frequency").small().color(amber));
            }
            if app.radio.connected {
                if app.entry.manual {
                    if ui.small_button("Follow radio").on_hover_text("Take band, mode and frequency from the radio again").clicked() {
                        app.entry.manual = false;
                    }
                } else {
                    ui.label(RichText::new("\u{25cf} live from radio").small().color(egui::Color32::from_rgb(0x3c, 0xc4, 0x7c)));
                }
            } else if app.settings.radio.tci_enabled {
                ui.label(RichText::new("manual").small().color(amber));
            }

            ui.separator();
            // Lock the QSO time now (otherwise the time is taken when the QSO is saved).
            let valid = app.call_is_valid();
            let mut locked = app.entry.locked_time.is_some();
            let label = match app.entry.locked_time {
                Some(t) => format!("Time locked {} UTC", t.format("%H:%M:%S")),
                None => "Lock time".to_string(),
            };
            if ui
                .add_enabled(valid, egui::Checkbox::new(&mut locked, label))
                .on_hover_text("Ticked: the QSO time is fixed now. Unticked: the time is taken when you save.")
                .on_disabled_hover_text("Enter a valid callsign first")
                .changed()
            {
                app.entry.locked_time = if locked { Some(App::now_utc()) } else { None };
            }
            let can_log = app.entry.call.trim().len() >= 3 && !app.entry.band.is_empty() && app.store.is_some();
            if ui.add_enabled(can_log, egui::Button::new(RichText::new("Log QSO").strong()).fill(theme::ACCENT.gamma_multiply(0.8))).on_hover_text(if cfg!(target_os = "macos") { "Ctrl+Enter, Cmd+Enter or Shift+Enter" } else { "Ctrl+Enter or Shift+Enter" }).clicked() {
                app.log_entry();
            }
            if ui.button("Clear").on_hover_text("Shift+Esc").clicked() {
                app.clear_entry();
            }
            if !app.entry.lookup_note.is_empty() {
                ui.label(RichText::new(&app.entry.lookup_note).small().weak());
            }
        });
    });
}

/// Tab / Shift+Tab: move to the next / previous entry field (skips buttons and
/// lists; skips frequency while it comes live from the radio).
pub fn tab_to_next(ctx: &egui::Context, backwards: bool, skip_freq: bool, contest: bool) -> bool {
    let Some(cur) = ctx.memory(|m| m.focused()) else { return false };
    let order: Vec<&str> = FIELDS
        .iter()
        .copied()
        .filter(|f| !(skip_freq && *f == "e_freq"))
        .filter(|f| contest || !f.starts_with("e_srx"))
        .collect();
    let Some(i) = order.iter().position(|n| Id::unique(*n) == cur) else { return false };
    let n = order.len();
    let next = if backwards { (i + n - 1) % n } else { (i + 1) % n };
    ctx.memory_mut(|m| m.request_focus(Id::unique(order[next])));
    true
}

/// Contest mode: pick the contest; the fields follow its exchange.
fn contest_row(app: &mut App, ui: &mut egui::Ui) {
    let accent = crate::theme::ACCENT;
    let preset = crate::contests::find(&app.settings.contest.contest_id);
    let mut pick: Option<String> = None;
    let mut pause = false;
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, accent.gamma_multiply(0.6)))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("CONTEST").strong().color(accent));
                    if ui.small_button("Pause").on_hover_text("Log normal QSOs for a while; the contest, serial and exchange are kept for when you resume").clicked() {
                        pause = true;
                    }
                });
                block(ui, 250.0, |ui| {
                    ui.add(egui::Label::new(RichText::new(preset.map(|p| p.exchange).unwrap_or("Contest")).small().weak()).truncate())
                        .on_hover_text(preset.map(|p| p.exchange).unwrap_or(""));
                    let shown = preset.map(|p| p.name.to_string()).unwrap_or_else(|| {
                        if app.settings.contest.contest_id.is_empty() { "Choose a contest".into() } else { app.settings.contest.contest_id.clone() }
                    });
                    egui::ComboBox::from_id_salt("contest_pick").selected_text(shown).width(240.0).height((ui.ctx().content_rect().height() * 0.7).max(200.0)).show_ui(ui, |ui| {
                        crate::ui::tight_menu(ui);
                        for p in crate::contests::PRESETS {
                            if ui.selectable_label(app.settings.contest.contest_id == p.id, p.name).on_hover_text(p.exchange).clicked() {
                                pick = Some(p.id.to_string());
                            }
                        }
                        ui.separator();
                        ui.label(RichText::new("Other contests (ADIF list)").small().weak());
                        for (name, id) in crate::settings::contest_list() {
                            if crate::contests::find(&id).is_some() {
                                continue;
                            }
                            if ui.selectable_label(app.settings.contest.contest_id == id, format!("{name}")).clicked() {
                                pick = Some(id);
                            }
                        }
                    });
                });
                ui.separator();
                let c = &mut app.settings.contest;
                block(ui, 110.0, |ui| {
                    ui.checkbox(&mut c.super_check, RichText::new("Super check").small()).on_hover_text("Suggest known contest calls (MASTER.SCP) while typing");
                });
                block(ui, 78.0, |ui| {
                    ui.checkbox(&mut c.use_serial, RichText::new("Sent #").small().weak()).on_hover_text("Running serial number; goes up by one after each logged QSO. Macro: {STX}");
                    ui.add_enabled(c.use_serial, egui::DragValue::new(&mut c.next_serial).range(1..=99999));
                });
                block(ui, 100.0, |ui| {
                    ui.label(RichText::new("Sent exch").small().weak());
                    ui.add(TextEdit::singleline(&mut c.exchange).desired_width(90.0).hint_text("zone, power…")).on_hover_text("Macro: {EXCH}");
                });
                ui.separator();
                let (want_serial, want_text) = match preset.map(|p| p.rcvd) {
                    Some(crate::contests::Rcvd::Serial) => (Some("Rcvd #"), None),
                    Some(crate::contests::Rcvd::Text(l)) => (None, Some(l)),
                    None => (Some("Rcvd #"), Some("Rcvd exch")),
                };
                if let Some(l) = want_serial {
                    block(ui, 76.0, |ui| {
                        ui.label(RichText::new(l).small().weak());
                        ui.add(TextEdit::singleline(&mut app.entry.srx).id(Id::unique("e_srx")).lock_focus(true).desired_width(60.0));
                    });
                }
                if let Some(l) = want_text {
                    block(ui, 130.0, |ui| {
                        ui.add(egui::Label::new(RichText::new(l).small().weak()).truncate());
                        let r = ui.add(TextEdit::singleline(&mut app.entry.srx_string).id(Id::unique("e_srxs")).lock_focus(true).desired_width(110.0));
                        if r.changed() {
                            app.entry.srx_string = app.entry.srx_string.to_ascii_uppercase();
                        }
                    });
                }
            });
        });
    if let Some(id) = pick {
        app.choose_contest(&id);
    }
    if pause {
        app.settings.contest.enabled = false;
        app.entry.srx.clear();
        app.entry.srx_string.clear();
        let _ = app.settings.save();
    }
}

/// Super Check Partial: known contest calls containing what's typed, and near misses
/// when the call isn't in the list. Click one to use it.
fn scp_row(app: &mut App, ui: &mut egui::Ui) {
    let call = app.entry.call.trim().to_ascii_uppercase();
    if call.len() < 2 {
        return;
    }
    if app.scp.len() == 0 {
        ui.label(RichText::new("Super Check Partial: list not downloaded yet").small().weak());
        return;
    }
    let partial: Vec<String> = app.scp.partial(&call, 24).into_iter().map(String::from).collect();
    let known = app.scp.contains(&call);
    let near: Vec<String> = if !known && call.len() >= 3 { app.scp.near(&call, 8).into_iter().map(String::from).collect() } else { vec![] };
    let mut pick: Option<String> = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("SCP").small().strong());
        if call.len() >= 3 && !known {
            ui.label(RichText::new(" not in SCP ").small().color(Color32::WHITE).background_color(Color32::from_rgb(0xd0, 0x8a, 0x10)))
                .on_hover_text("Not in the Super Check Partial list of active contest calls: check the call");
        }
        for c in &near {
            if ui.add(egui::Button::new(RichText::new(c).monospace().strong()).small()).on_hover_text("Near miss: one character different").clicked() {
                pick = Some(c.clone());
            }
        }
        if !near.is_empty() && !partial.is_empty() {
            ui.separator();
        }
        for c in &partial {
            let txt = if *c == call { RichText::new(c).monospace().strong() } else { RichText::new(c).monospace() };
            if ui.add(egui::Button::new(txt).small().frame(false)).clicked() {
                pick = Some(c.clone());
            }
        }
        if partial.len() >= 24 {
            ui.label(RichText::new("…").weak());
        }
    });
    if let Some(c) = pick {
        app.entry.call = c;
        app.on_call_changed();
        app.entry.focus_call = true;
    }
}

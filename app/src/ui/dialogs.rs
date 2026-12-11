//! Edit-QSO window and delete confirmation.

use crate::app::App;
use egui::{RichText, TextEdit};

pub fn show(app: &mut App, ctx: &egui::Context) {
    edit(app, ctx);
    confirm_delete(app, ctx);
}

fn row(ui: &mut egui::Ui, label: &str, v: &mut String) {
    ui.label(label);
    ui.add(TextEdit::singleline(v).desired_width(260.0));
    ui.end_row();
}

fn edit(app: &mut App, ctx: &egui::Context) {
    let Some((q, when)) = app.editing.as_mut() else { return };
    let mut save = false;
    let mut close = false;
    let mut delete = None;
    // The typed text is kept between frames: rebuilding it from the parsed number each
    // frame dropped a trailing "." and so cut the frequency to whole kHz.
    let freq_id = egui::Id::unique("edit_freq_text");
    let mut freq = ctx
        .data(|d| d.get_temp::<String>(freq_id))
        .filter(|t| t.trim().parse::<f64>().ok() == q.freq_khz)
        .unwrap_or_else(|| q.freq_khz.map(|f| f.to_string()).unwrap_or_default());
    let mut open = true;
    let mut call_changed = false;
    // Ctrl/Cmd+Enter or Shift+Enter saves and closes, as it logs a QSO in the main entry.
    // Ctrl is accepted on the Mac too, where `command` is Cmd.
    let save_key = ctx.input(|i| {
        (i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift) && i.key_pressed(egui::Key::Enter)
    });
    egui::Window::new(format!("Edit QSO — {}", q.call))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .max_height(ctx.content_rect().height() - 20.0)
        .vscroll(true)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Grid::new("edit").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Call");
                if ui.add(TextEdit::singleline(&mut q.call).desired_width(260.0)).changed() {
                    q.call = q.call.to_ascii_uppercase();
                    call_changed = true;
                }
                ui.end_row();
                ui.label("");
                ui.label(RichText::new(format!("{} · CQ {} · ITU {}", q.country, q.cqz.unwrap_or(0), q.ituz.unwrap_or(0))).small().weak());
                ui.end_row();
                row(ui, "Start (UTC)", when);
                // Band follows the frequency (an old QSO without one keeps its band).
                ui.label("Band");
                let mut band = q.band.clone();
                ui.add(TextEdit::singleline(&mut band).interactive(false).desired_width(260.0)).on_hover_text("Band, from the frequency");
                ui.end_row();
                row(ui, "Mode", &mut q.mode);
                ui.label("Frequency (kHz)");
                if ui.add(TextEdit::singleline(&mut freq).desired_width(260.0)).changed() {
                    q.freq_khz = freq.trim().parse().ok();
                    ctx.data_mut(|d| d.insert_temp(freq_id, freq.clone()));
                    if let Some(b) = q.freq_khz.and_then(logcore::band::band_for_khz) {
                        q.band = b.to_string();
                    }
                }
                ui.end_row();
                row(ui, "RST sent", &mut q.rst_sent);
                row(ui, "RST rcvd", &mut q.rst_rcvd);
                row(ui, "Name", &mut q.name);
                {
                    let key = logcore::model::NICKNAME;
                    let mut v = q.extra.get(key).cloned().unwrap_or_default();
                    ui.label("Nickname");
                    if ui.add(TextEdit::singleline(&mut v).desired_width(260.0)).changed() {
                        if v.trim().is_empty() {
                            q.extra.remove(key);
                        } else {
                            q.extra.insert(key.to_string(), v);
                        }
                    }
                    ui.end_row();
                }
                row(ui, "QTH", &mut q.qth);
                row(ui, "Grid", &mut q.grid);
                row(ui, "Comment", &mut q.comment);
                for (key, label) in [("CONTEST_ID", "Contest ID"), ("STX", "Sent #"), ("STX_STRING", "Sent exch"), ("SRX", "Rcvd #"), ("SRX_STRING", "Rcvd exch")] {
                    let mut v = q.extra.get(key).cloned().unwrap_or_default();
                    ui.label(label);
                    if ui.add(TextEdit::singleline(&mut v).desired_width(260.0)).changed() {
                        if v.trim().is_empty() {
                            q.extra.remove(key);
                        } else {
                            q.extra.insert(key.to_string(), v);
                        }
                    }
                    ui.end_row();
                }
                row(ui, "Notes", &mut q.notes);
            });
            if !q.confirmations.is_empty() {
                ui.separator();
                ui.label(RichText::new("Confirmations").strong());
                egui::Grid::new("conf").spacing([12.0, 2.0]).show(ui, |ui| {
                    for c in &q.confirmations {
                        ui.label(&c.service);
                        ui.label(format!("sent {}", c.sent));
                        ui.label(format!("rcvd {}", c.rcvd));
                        ui.end_row();
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Save").strong()).clicked() {
                    save = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
                ui.add_space(40.0);
                if ui.button("Delete…").clicked() {
                    delete = q.id;
                }
            });
        });
    if call_changed {
        app.edit_call_changed();
    }
    if save_key {
        save = true;
    }
    if save {
        app.edit_orig = None;
        let (mut q, when) = app.editing.take().unwrap();
        match chrono::NaiveDateTime::parse_from_str(when.trim(), "%Y-%m-%d %H:%M:%S") {
            Ok(t) => {
                q.start = t;
                q.call = q.call.trim().to_ascii_uppercase();
                if let Some(e) = app.cty.lookup(&q.call) {
                    if Some(e.dxcc) != q.dxcc {
                        q.dxcc = Some(e.dxcc);
                        q.country = e.name;
                        q.cqz = Some(e.cqz);
                        q.ituz = Some(e.ituz);
                        q.cont = e.cont;
                    }
                }
                app.save_edit(q);
            }
            Err(_) => {
                app.toast("Start time must look like 2026-11-29 14:05:00");
                app.editing = Some((q, when));
            }
        }
    } else if close || !open {
        app.editing = None;
        app.edit_orig = None;
    } else if delete.is_some() {
        app.editing = None;
        app.edit_orig = None;
        app.confirm_delete = delete;
    }
}

fn confirm_delete(app: &mut App, ctx: &egui::Context) {
    let Some(id) = app.confirm_delete else { return };
    let desc = app.log.iter().find(|q| q.id == Some(id)).map(|q| format!("{} on {} {} at {}", q.call, q.band, q.mode, q.start.format("%Y-%m-%d %H:%M"))).unwrap_or_default();
    let resp = egui::Modal::new(egui::Id::unique("confirm_delete")).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.heading("Delete this QSO?");
        ui.label(desc);
        ui.add_space(8.0);
        let mut r = None;
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Delete").color(egui::Color32::from_rgb(0xd0, 0x30, 0x30))).clicked() {
                r = Some(true);
            }
            if ui.button("Keep").clicked() {
                r = Some(false);
            }
        });
        r
    });
    match resp.inner {
        Some(true) => {
            app.confirm_delete = None;
            app.delete_qso(id);
        }
        Some(false) => app.confirm_delete = None,
        None if resp.should_close() => app.confirm_delete = None,
        None => {}
    }
}

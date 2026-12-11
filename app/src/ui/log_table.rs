//! Logbook grid: virtualised, so it stays smooth with any number of QSOs.

use crate::app::App;
use egui::{RichText, TextEdit};
use egui_extras::{Column, TableBuilder};

pub fn table(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Logbook").strong());
        // Actions for the selected QSO (also: double-click to edit, right-click menu, Delete key).
        let sel = app.selected.and_then(|id| app.log.iter().position(|q| q.id == Some(id)));
        if ui.add_enabled(sel.is_some(), egui::Button::new("Edit")).on_hover_text("Edit the selected QSO (or double-click it)").clicked() {
            if let Some(i) = sel {
                let q = app.log[i].clone();
                let when = q.start.format("%Y-%m-%d %H:%M:%S").to_string();
                app.edit_orig = Some(q.clone());
                app.editing = Some((q, when));
            }
        }
        if ui.add_enabled(sel.is_some(), egui::Button::new("Delete")).on_hover_text("Delete the selected QSO (Delete key)").clicked() {
            app.confirm_delete = app.selected;
        }
        if ui.add(TextEdit::singleline(&mut app.filter).hint_text("Filter: call, country, band, mode, name, contest").desired_width(260.0)).changed() {
            app.filter_dirty = true;
        }
        app.refilter();
        if !app.filter.is_empty() {
            ui.label(RichText::new(format!("{} of {}", app.filtered.len(), app.log.len())).weak());
        }
    });
    ui.add_space(4.0);

    let row_h = ui.text_style_height(&egui::TextStyle::Body) + 2.0; // tight rows: more QSOs per screen
    let contest = app.settings.contest.enabled;
    let mut open: Option<usize> = None;
    let mut delete: Option<i64> = None;
    let selected = app.selected;
    let mut new_sel = None;
    ui.spacing_mut().item_spacing.y = 0.0; // the table adds this between rows
    // Plain (non-selectable) text, so hovering or clicking on a cell's text acts on the row.
    ui.style_mut().interaction.selectable_labels = false;
    let fit = fit_widths(app, ui);
    // Rounded fitted widths in the layout id: a new font, size or wider value starts fresh
    // from the fitted widths instead of a remembered (too wide) layout.
    let fit_key: Vec<u32> = fit.iter().map(|w| w.round() as u32).collect();
    let mut tb = TableBuilder::new(ui)
        // separate column layout memory for contest mode (different columns)
        .id_salt((if contest { "log_contest" } else { "log" }, fit_key))
        .striped(true)
        .resizable(true)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::initial(fit[5]))
        .column(Column::initial(fit[0]).clip(true))
        .column(Column::initial(fit[1]).clip(true))
        .column(Column::initial(fit[2]).clip(true))
        .column(Column::initial(fit[3]).clip(true));
    if !contest {
        // RST columns (hidden in contest mode, where it's always 599/59)
        tb = tb.column(Column::initial(fit[4]).clip(true)).column(Column::initial(fit[4]).clip(true));
    }
    tb.column(Column::initial(130.0).clip(true))
        .column(Column::initial(105.0).clip(true)) // country: the first word or two is enough
        .column(Column::initial(60.0))
        .column(Column::initial(40.0))
        .column(Column::remainder().clip(true))
        .min_scrolled_height(0.0)
        // Fill down to the status bar, so the column lines meet its border.
        .auto_shrink([false, false])
        .header(row_h, |mut h| {
            // Contest mode: the exchange replaces name and country.
            let (c7, c8) = if contest { ("Sent exch", "Rcvd exch") } else { ("Name", "Country") };
            for t in ["UTC", "Call", "Band", "Mode", "kHz", "Sent", "Rcvd", c7, c8, "Grid", "LoTW", "Comment"] {
                if contest && (t == "Sent" || t == "Rcvd") {
                    continue;
                }
                h.col(|ui| {
                    ui.label(RichText::new(t).strong());
                });
            }
        })
        .body(|body| {
            body.rows(row_h, app.filtered.len(), |mut row| {
                let i = app.filtered[row.index()];
                let q = &app.log[i];
                row.set_selected(selected.is_some() && q.id == selected);
                row.col(|ui| {
                    ui.label(RichText::new(q.start.format("%Y-%m-%d %H:%M").to_string()).monospace());
                });
                row.col(|ui| {
                    ui.label(RichText::new(&q.call).monospace().strong());
                });
                row.col(|ui| {
                    ui.label(&q.band);
                });
                row.col(|ui| {
                    ui.label(&q.mode);
                });
                row.col(|ui| {
                    ui.label(q.freq_khz.map(|f| format!("{f:.1}")).unwrap_or_default());
                });
                if !contest {
                    row.col(|ui| {
                        ui.label(&q.rst_sent);
                    });
                    row.col(|ui| {
                        ui.label(&q.rst_rcvd);
                    });
                }
                row.col(|ui| {
                    if contest {
                        ui.label(RichText::new(exch(q, "STX", "STX_STRING")).monospace());
                    } else {
                        ui.label(&q.name);
                    }
                });
                row.col(|ui| {
                    if contest {
                        ui.label(RichText::new(exch(q, "SRX", "SRX_STRING")).monospace());
                    } else {
                        ui.label(&q.country);
                    }
                });
                row.col(|ui| {
                    ui.label(&q.grid);
                });
                row.col(|ui| {
                    if q.confirmation("LOTW").map(|c| c.rcvd == "Yes").unwrap_or(false) {
                        ui.label(RichText::new("✔").color(egui::Color32::from_rgb(0x3c, 0xb3, 0x71)));
                    }
                });
                row.col(|ui| {
                    ui.label(&q.comment);
                });
                let resp = row.response();
                if resp.clicked() {
                    new_sel = Some(q.id);
                }
                if resp.double_clicked() {
                    open = Some(i);
                }
                let id = q.id;
                resp.context_menu(|ui| {
                    if ui.button("Edit…").clicked() {
                        open = Some(i);
                        ui.close();
                    }
                    if ui.button("Delete…").clicked() {
                        delete = id;
                        ui.close();
                    }
                });
            });
        });
    if let Some(s) = new_sel {
        app.selected = s;
    }
    if let Some(i) = open {
        let q = app.log[i].clone();
        let when = q.start.format("%Y-%m-%d %H:%M:%S").to_string();
        app.edit_orig = Some(q.clone());
        app.editing = Some((q, when));
    }
    if delete.is_some() {
        app.confirm_delete = delete;
    }
}

/// Widths of the narrow columns fitted to their content in the current font and size:
/// [Call, Band, Mode, kHz, RST, UTC]. Each is the wider of its header and what fits 99% of
/// the log. Recomputed only when the log grows or shrinks or the font or size changes.
fn fit_widths(app: &App, ui: &egui::Ui) -> [f32; 6] {
    let body = egui::TextStyle::Body.resolve(ui.style());
    let mono = egui::TextStyle::Monospace.resolve(ui.style());
    let painter = ui.painter();
    let measure = |s: &str, f: &egui::FontId| painter.layout_no_wrap(s.to_owned(), f.clone(), egui::Color32::WHITE).size().x;
    // A probe measured in both fonts stands for "the font": it changes with the font choice
    // and size, but only once a new font is actually in use (egui swaps fonts a frame later).
    let probe = (measure("Mode 0123", &body).to_bits(), measure("W1AW", &mono).to_bits());
    let key = (app.log.len(), probe);
    let id = egui::Id::unique("log_fit_widths");
    if let Some((k, w)) = ui.data(|d| d.get_temp::<((usize, (u32, u32)), [f32; 6])>(id)) {
        if k == key {
            return w;
        }
    }
    // Width that fits 99% of the QSOs: a handful of odd values (a 10 GHz frequency, a long
    // portable call, a rare mode name) clip instead of widening the column for everyone.
    let fit = |header: &str, font: &egui::FontId, vals: &mut dyn Iterator<Item = String>| {
        let mut counts = std::collections::HashMap::<String, usize>::new();
        let mut n = 0;
        for v in vals {
            *counts.entry(v).or_default() += 1;
            n += 1;
        }
        let mut sized: Vec<(f32, usize)> = counts.iter().map(|(v, c)| (measure(v, font), *c)).collect();
        sized.sort_by(|a, b| a.0.total_cmp(&b.0));
        let need = n - n / 100;
        let mut seen = 0;
        let mut w = 0.0;
        for (vw, c) in sized {
            if seen >= need {
                break;
            }
            w = vw;
            seen += c;
        }
        w.max(measure(header, &body))
    };
    let log = &app.log;
    // Calls and frequencies vary too much to measure each distinct one: their shape stands in
    // ("W" per character for the monospace call, "8" per digit for the frequency).
    let call = fit("Call", &mono, &mut log.iter().map(|q| "W".repeat(q.call.chars().count())));
    let band = fit("Band", &body, &mut log.iter().map(|q| q.band.clone()));
    let mode = fit("Mode", &body, &mut log.iter().map(|q| q.mode.clone()));
    let khz = fit("kHz", &body, &mut log.iter().filter_map(|q| q.freq_khz).map(|f| format!("{f:.1}").replace(|c: char| c.is_ascii_digit(), "8")));
    let rst = fit("Rcvd", &body, &mut log.iter().flat_map(|q| [q.rst_sent.clone(), q.rst_rcvd.clone()])).max(measure("Sent", &body));
    let utc = measure("2026-12-31 23:59", &mono).max(measure("UTC", &body));
    // The table already leaves a gap between columns; this is just breathing room.
    let pad = 4.0;
    // Calls get two characters' slack on top: the longer portable calls stay readable.
    let call = call + measure("WW", &mono);
    let w = [call + pad, band + pad, mode + pad, khz + pad, rst + pad, utc + pad];
    ui.data_mut(|d| d.insert_temp(id, (key, w)));
    w
}

/// Serial (3 digits) and exchange text, e.g. "007 28".
fn exch(q: &logcore::Qso, serial: &str, text: &str) -> String {
    let mut parts = Vec::new();
    if let Some(s) = q.extra.get(serial) {
        parts.push(format!("{:0>3}", s));
    }
    if let Some(s) = q.extra.get(text) {
        parts.push(s.clone());
    }
    parts.join(" ")
}

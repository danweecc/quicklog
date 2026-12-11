//! Worked-before panel: band/mode grid for the entity and previous QSOs with the call.

use crate::app::App;
use egui::{Color32, RichText};
use logcore::band::MAIN_BANDS;
use logcore::worked::WorkedIndex;

pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    // Fixed width: a wide history scrolls sideways instead of growing the panel,
    // which would squeeze the entry form.
    egui::ScrollArea::horizontal().id_salt("worked_h").auto_shrink([false, true]).show(ui, |ui| content(app, ui));
}

fn content(app: &mut App, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.label(RichText::new("Worked before").strong());
    let call = app.entry.call.trim().to_ascii_uppercase();
    if call.len() < 3 {
        ui.label(RichText::new("Type a callsign to see its history.").weak());
        return;
    }
    let dark = ui.visuals().dark_mode;
    // Entity band grid
    if let Some(e) = &app.entry.entity {
        let stat = app.worked.entity(e.dxcc).cloned().unwrap_or_default();
        ui.label(RichText::new(format!("{} — {} QSOs", e.name, stat.count)).weak());
        egui::Grid::new("bandgrid").spacing([2.0, 2.0]).min_col_width(22.0).show(ui, |ui| {
            ui.label("");
            for b in MAIN_BANDS.iter().take(11) {
                ui.label(RichText::new(b.trim_end_matches('m')).small().weak());
            }
            ui.end_row();
            for (mi, name) in ["CW", "PH", "DG"].iter().enumerate() {
                ui.label(RichText::new(*name).small().weak());
                for b in MAIN_BANDS.iter().take(11) {
                    let (_, _, per) = WorkedIndex::band_grid(stat.worked, stat.confirmed, b);
                    let (w, c) = per[mi];
                    let (txt, col) = match (w, c) {
                        (_, true) => ("●", Color32::from_rgb(0x3c, 0xb3, 0x71)),
                        (true, false) => ("●", if dark { Color32::from_rgb(0xe0, 0xa0, 0x20) } else { Color32::from_rgb(0xc0, 0x80, 0x00) }),
                        _ => ("·", Color32::GRAY),
                    };
                    ui.label(RichText::new(txt).color(col).small());
                }
                ui.end_row();
            }
        });
        let green = Color32::from_rgb(0x3c, 0xb3, 0x71);
        let amber = if dark { Color32::from_rgb(0xe0, 0xa0, 0x20) } else { Color32::from_rgb(0xc0, 0x80, 0x00) };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new("●").small().color(green));
            ui.label(RichText::new("confirmed").small().weak());
            ui.add_space(8.0);
            ui.label(RichText::new("●").small().color(amber));
            ui.label(RichText::new("worked").small().weak());
        });
    }
    ui.separator();
    // Previous QSOs with this call (exact or portable variants)
    let base = call.split('/').max_by_key(|p| p.len()).unwrap_or("").to_string();
    let prev: Vec<&logcore::Qso> = app.log.iter().filter(|q| q.call == call || q.call.split('/').any(|p| p == base)).take(200).collect();
    if prev.is_empty() {
        ui.label(RichText::new(format!("{call}: first contact")).weak());
        return;
    }
    ui.label(RichText::new(format!("{} previous QSO{}", prev.len(), if prev.len() == 1 { "" } else { "s" })).weak());
    egui::ScrollArea::vertical().id_salt("prev").auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("prevq").striped(true).spacing([10.0, 0.0]).min_row_height(ui.text_style_height(&egui::TextStyle::Body) + 2.0).show(ui, |ui| {
            for q in prev {
                ui.label(RichText::new(q.start.format("%Y-%m-%d").to_string()).monospace());
                ui.label(&q.band);
                ui.label(&q.mode);
                ui.label(format!("{}/{}", q.rst_sent, q.rst_rcvd));
                ui.label(if q.is_confirmed() { RichText::new("✔").color(Color32::from_rgb(0x3c, 0xb3, 0x71)) } else { RichText::new("") });
                ui.end_row();
            }
        });
    });
}

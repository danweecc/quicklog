//! SSTV window, Send tab: pick a picture from the library, choose the mode and the text,
//! check the preview, transmit over TCI.

use crate::app::App;
use egui::{Color32, RichText, Sense, Stroke, TextureHandle, TextureOptions};
use radio::tci::{Command, TxProgress};
use sstv::Picture;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

#[derive(Default)]
pub struct State {
    lib: Vec<PathBuf>,
    listed: bool,
    thumbs: HashMap<PathBuf, Option<TextureHandle>>,
    pick: Option<PathBuf>,
    src: Option<(PathBuf, Arc<image::RgbImage>)>,
    /// Composed picture, what it was made from, and its texture.
    preview: Option<(String, Arc<Picture>, TextureHandle)>,
    run: Option<Run>,
    note: String,
}

struct Run {
    progress: Arc<TxProgress>,
    total: usize,
    secs: f32,
    started: Instant,
}

fn mm_ss(s: f32) -> String {
    let s = s.max(0.0).round() as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn body(app: &mut App, ui: &mut egui::Ui) {
    let slim = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, super::sstv::BAR_MARGIN_Y));
    if !app.sstv_ui.tx.listed {
        app.sstv_ui.tx.listed = true;
        app.sstv_ui.tx.lib = crate::sstv_tx::list();
        if app.sstv_ui.tx.pick.is_none() {
            app.sstv_ui.tx.pick = app.sstv_ui.tx.lib.first().cloned();
        }
    }
    let mode = sstv::modes::by_name(&app.settings.appearance.sstv_tx_mode).unwrap_or(&sstv::MODES[0]);
    let mut mode_name = mode.short.to_string();
    let mut back = false;
    let mut add = false;

    // Finished transmission?
    if let Some(r) = &app.sstv_ui.tx.run {
        if r.progress.done.load(Ordering::Relaxed) {
            let err = r.progress.error.lock().unwrap().clone();
            app.sstv_ui.tx.note = match err {
                Some(e) => format!("Not sent: {e}"),
                None if r.progress.sent.load(Ordering::Relaxed) >= r.total => "Sent".into(),
                None => "Stopped".into(),
            };
            app.sstv_ui.tx.run = None;
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
    let sending = app.sstv_ui.tx.run.is_some();

    egui::Panel::top("sstv_send_top").frame(slim).show(ui, |ui| {
        ui.horizontal(|ui| {
            let mut send = true;
            super::sstv::tabs(ui, &mut send);
            back = !send;
            ui.add_enabled_ui(!sending, |ui| {
                egui::ComboBox::from_id_salt("sstv_tx_mode")
                    .selected_text(mode.name)
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        crate::ui::tight_menu(ui);
                        for m in sstv::MODES {
                            ui.selectable_value(&mut mode_name, m.short.to_string(), m.name);
                        }
                    })
                    .response
                    .on_hover_text("Mode to send in");
            });
            ui.label(RichText::new(mm_ss(mode.duration_s() as f32 + 1.4)).monospace().weak()).on_hover_text("Length of the transmission");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Folder").on_hover_text("Open the picture library folder").clicked() {
                    let dir = crate::sstv_tx::library();
                    let _ = std::fs::create_dir_all(&dir);
                    open_path(&dir);
                }
                if ui.small_button("Add pictures…").on_hover_text("Copy pictures into the library").clicked() {
                    add = true;
                }
            });
        });
    });

    let st = &mut app.sstv_ui.tx;
    let mut transmit = false;
    let mut stop = false;
    egui::Panel::bottom("sstv_send_bottom").frame(slim).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!sending, |ui| {
                ui.checkbox(&mut app.settings.appearance.sstv_tx_call, "Callsign").on_hover_text("Put your callsign large at the top");
                ui.add(
                    egui::TextEdit::multiline(&mut app.settings.appearance.sstv_tx_text)
                        .desired_rows(2)
                        .desired_width(ui.available_width() - 150.0)
                        .hint_text("Text at the bottom: {CALL} UR {RS} …"),
                )
                .on_hover_text("One line per line on the picture. Macros: {CALL} {RS} (595 unless a report is filled in) {RST} {NAME} {OM} {MYCALL} {MYNAME} {MYQTH} {MYGRID} …");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(r) = &st.run {
                    if ui.button(RichText::new("Stop").strong()).on_hover_text("Stop sending and go back to receive (Esc)").clicked() {
                        stop = true;
                    }
                    let f = r.progress.sent.load(Ordering::Relaxed) as f32 / r.total.max(1) as f32;
                    let done = r.started.elapsed().as_secs_f32().min(r.secs);
                    ui.add(egui::ProgressBar::new(f).desired_width(110.0).text(format!("{} / {}", mm_ss(done), mm_ss(r.secs))));
                } else {
                    let ok = app.radio.connected && st.preview.is_some();
                    let b = egui::Button::new(RichText::new("Transmit").strong().color(Color32::WHITE)).fill(Color32::from_rgb(0xc0, 0x30, 0x30));
                    let tip = if !app.radio.connected { "Radio not connected" } else { "Key the radio and send this picture as audio over TCI. Esc or Stop ends it." };
                    if ui.add_enabled(ok, b).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                        transmit = true;
                    }
                }
            });
        });
        if !st.note.is_empty() {
            ui.label(RichText::new(&st.note).small().weak());
        }
        // Library strip.
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                if st.lib.is_empty() {
                    ui.label(RichText::new("No pictures yet: Add pictures… copies some into the library.").weak());
                }
                let mut loaded = 0;
                for p in st.lib.clone() {
                    let h = 56.0;
                    let tex = st.thumbs.entry(p.clone()).or_insert_with(|| None);
                    if tex.is_none() && loaded < 2 {
                        loaded += 1;
                        if let Some(img) = crate::sstv_tx::load(&p) {
                            let t = image::imageops::thumbnail(&img, (h * 2.0 * img.width() as f32 / img.height().max(1) as f32) as u32, (h * 2.0) as u32);
                            let ci = egui::ColorImage::from_rgb([t.width() as usize, t.height() as usize], t.as_raw());
                            *tex = Some(ui.ctx().load_texture(format!("sstv-lib-{}", p.display()), ci, TextureOptions::LINEAR));
                        }
                    }
                    let r = match tex {
                        Some(t) => {
                            let s = t.size_vec2();
                            ui.add(egui::Image::new((t.id(), egui::vec2(h * s.x / s.y, h))).sense(Sense::click()))
                        }
                        None => {
                            ui.ctx().request_repaint();
                            ui.add_sized([h * 1.3, h], egui::Label::new(RichText::new("…").weak()).sense(Sense::click()))
                        }
                    };
                    if st.pick.as_ref() == Some(&p) {
                        ui.painter().rect_stroke(r.rect.expand(1.0), 2.0, Stroke::new(2.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
                    }
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if r.on_hover_text(name).clicked() && !sending {
                        st.pick = Some(p.clone());
                    }
                }
            });
        });
    });

    // Compose the preview when anything it depends on changes.
    if st.src.as_ref().map(|s| &s.0) != st.pick.as_ref() {
        st.src = st.pick.as_ref().and_then(|p| crate::sstv_tx::load(p).map(|i| (p.clone(), Arc::new(i))));
    }
    let call = if app.settings.appearance.sstv_tx_call { app.settings.station.callsign.trim().to_string() } else { String::new() };
    let text: String = app.settings.appearance.sstv_tx_text.lines().map(|l| app.expand_macro(l)).collect::<Vec<_>>().join("\n");
    let st = &mut app.sstv_ui.tx;
    if let Some((path, img)) = &st.src {
        let key = format!("{}|{}|{}|{}", path.display(), mode.short, call, text);
        if st.preview.as_ref().map(|p| &p.0) != Some(&key) {
            let pic = crate::sstv_tx::compose(img, mode, &call, &text);
            let ci = egui::ColorImage::from_rgb([pic.width, pic.height], &pic.px);
            match &mut st.preview {
                Some((k, p, t)) => {
                    t.set(ci, TextureOptions::LINEAR);
                    *k = key;
                    *p = Arc::new(pic);
                }
                None => st.preview = Some((key, Arc::new(pic), ui.ctx().load_texture("sstv-tx-preview", ci, TextureOptions::LINEAR))),
            }
        }
    } else {
        st.preview = None;
    }

    egui::CentralPanel::default().show(ui, |ui| match &st.preview {
        Some((_, pic, tex)) => {
            let avail = ui.available_size();
            let aspect = pic.width as f32 / pic.height as f32;
            let w = avail.x.min(avail.y * aspect).max(10.0);
            ui.vertical_centered(|ui| ui.add(egui::Image::new((tex.id(), egui::vec2(w, w / aspect)))));
        }
        None => {
            ui.centered_and_justified(|ui| ui.label(RichText::new("Pick a picture from the library below.").weak()));
        }
    });

    if sending && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        stop = true;
    }
    if stop {
        if let Some(t) = &app.tci {
            t.send(Command::TxAudioStop);
        }
    }
    if transmit {
        if let (Some(t), Some((_, pic, _))) = (&app.tci, &st.preview) {
            let audio = crate::sstv_tx::audio(pic);
            let total = audio.len();
            let progress = Arc::new(TxProgress::default());
            t.send(Command::TxAudio { samples: Arc::new(audio), rate: crate::sstv_tx::TX_RATE, progress: progress.clone() });
            st.run = Some(Run { progress, total, secs: total as f32 / crate::sstv_tx::TX_RATE as f32, started: Instant::now() });
            st.note = format!("Sending {}", pic.mode.name);
        }
    }
    if add {
        if let Some(files) = rfd::FileDialog::new().add_filter("Pictures", &["png", "jpg", "jpeg", "bmp", "gif", "webp"]).pick_files() {
            match crate::sstv_tx::add(&files) {
                Ok(()) => st.note = format!("{} picture(s) added", files.len()),
                Err(e) => st.note = format!("Couldn't add: {e}"),
            }
            st.listed = false;
            if st.pick.is_none() {
                st.pick = files.first().and_then(|f| f.file_name()).map(|n| crate::sstv_tx::library().join(n));
            }
        }
    }
    if mode_name != app.settings.appearance.sstv_tx_mode {
        app.settings.appearance.sstv_tx_mode = mode_name;
    }
    if back {
        app.sstv_ui.send = false;
    }
}

fn open_path(p: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

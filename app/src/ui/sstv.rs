//! SSTV window (its own window): the picture or WeFax chart coming in, or one picked from
//! the gallery of received pictures below it.

use crate::app::App;
use crate::sstv::Ctl;
use egui::{Color32, RichText, Sense, Stroke, TextureHandle, TextureOptions};
use std::collections::HashMap;

#[derive(Default)]
pub struct State {
    /// The Send tab is showing.
    pub send: bool,
    pub tx: super::sstv_send::State,
    /// Gallery picture shown instead of the live one (its Arc address).
    selected: Option<usize>,
    /// The big picture's texture, what it shows, and when it was last uploaded.
    tex: Option<(Shown, TextureHandle, std::time::Instant)>,
    /// Small copies of the gallery pictures, by gallery key (uploaded once each).
    thumbs: HashMap<usize, TextureHandle>,
    thumbs_version: u64,
    /// Hand-set slant (ppm), shift (pixels) and smoothing of the newest picture, and its key.
    adj: (f64, f64, f32),
    adj_for: usize,
    /// Width of the top bar's right-hand buttons last frame, so the status never runs into them.
    right_w: f32,
    /// The screen was cleared while this picture (gallery key) was the newest: it is not
    /// shown again until a new one comes in.
    cleared: Option<usize>,
    /// Delete was pressed once for this picture (gallery key): the next press deletes it.
    confirm_delete: Option<usize>,
    /// A saved picture whose recording was asked for (gallery key), and whether it has one.
    raw_asked: Option<(usize, bool)>,
    /// Place and size saved in the settings when the window opened (Some(None): open, nothing
    /// saved). The window is built from this fixed value, never from its live size, so egui
    /// does not fight the user resizing it. None: the window is closed.
    opened_with: Option<Option<[f32; 4]>>,
    /// The window's own screen scale (points to pixels), last seen.
    ppp: Option<f32>,
    /// When the operator last closed the window (a close just before QuickLog exits is taken
    /// as part of the shutdown).
    pub closed_at: Option<std::time::Instant>,
    /// A close during shutdown was ignored (and journaled once).
    close_ignored: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Live(u64),
    Saved(usize),
}

/// Thumbnails are shown this high (points) in the gallery strip.
const THUMB_H: f32 = 56.0;
/// Pixels a thumbnail is made with: twice its height on the screen (sharp on a HiDPI screen),
/// at most four times that wide.
const THUMB_PX: usize = 2 * THUMB_H as usize;
/// The big picture is never uploaded larger than this on either side (a WeFax chart can be
/// 1810 x 4000).
const BIG_PX: usize = 4096;

/// The picture, scaled down (averaging the pixels each new pixel covers) to fit `max_w` x
/// `max_h`; as it is if it fits already.
fn image(p: &sstv::Picture, max_w: usize, max_h: usize) -> egui::ColorImage {
    let ch = p.channels();
    let (sw, sh) = (p.width, p.height.min(p.px.len() / (ch * p.width.max(1))));
    let scale = (max_w as f64 / sw.max(1) as f64).min(max_h as f64 / sh.max(1) as f64);
    if scale >= 1.0 || sw == 0 || sh == 0 {
        return color_image([sw, sh], &p.px[..sw * sh * ch], ch);
    }
    let dw = ((sw as f64 * scale).round() as usize).max(1);
    let dh = ((sh as f64 * scale).round() as usize).max(1);
    let mut out = Vec::with_capacity(dw * dh * ch);
    for dy in 0..dh {
        let (y0, y1) = (dy * sh / dh, ((dy + 1) * sh / dh).max(dy * sh / dh + 1));
        for dx in 0..dw {
            let (x0, x1) = (dx * sw / dw, ((dx + 1) * sw / dw).max(dx * sw / dw + 1));
            let mut sum = [0u32; 3];
            for y in y0..y1 {
                let row = &p.px[(y * sw + x0) * ch..(y * sw + x1) * ch];
                for px in row.chunks_exact(ch) {
                    for (s, &v) in sum.iter_mut().zip(px) {
                        *s += v as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            out.extend(sum[..ch].iter().map(|c| ((c + n / 2) / n) as u8));
        }
    }
    color_image([dw, dh], &out, ch)
}

/// An egui image from pixels of `ch` bytes (1: grey, 3: RGB).
fn color_image(size: [usize; 2], px: &[u8], ch: usize) -> egui::ColorImage {
    if ch == 1 {
        egui::ColorImage::from_gray(size, px)
    } else {
        egui::ColorImage::from_rgb(size, px)
    }
}

use crate::sstv::key;

pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.settings.appearance.show_sstv {
        // Closed (from its title bar or the menu): keep its place and size for next time,
        // and give the pictures' GPU memory back.
        if app.sstv_ui.opened_with.take().is_some() {
            let _ = app.settings.save();
            app.sstv_ui.tex = None;
            app.sstv_ui.thumbs.clear();
        }
        return;
    }
    const MIN: [f32; 2] = [360.0, 320.0];
    let saved = *app.sstv_ui.opened_with.get_or_insert(app.settings.appearance.sstv_window);
    let vid = egui::ViewportId::from_hash_of("quicklog-sstv");
    let mut builder = egui::ViewportBuilder::default().with_title("QuickLog SSTV").with_min_inner_size(MIN);
    builder = match saved {
        Some([x, y, w, h]) => builder.with_position([x, y]).with_inner_size([w.max(MIN[0]), h.max(MIN[1])]),
        None => builder.with_inner_size([720.0, 600.0]),
    };
    // No bigger than the GPU can draw, like the main window. The SSTV window may be on a screen
    // with another scale: the cap is for the finer of the two.
    if app.max_window_pts > 0.0 {
        let main_ppp = ctx.pixels_per_point();
        let ppp = app.sstv_ui.ppp.unwrap_or(main_ppp).max(main_ppp);
        let max = app.max_window_pts * main_ppp / ppp;
        builder = builder.with_max_inner_size([max, max]);
    }
    let mut close = false;
    ctx.show_viewport_immediate(vid, builder, |ui, class| {
        let (ppp, outer, inner, close_requested) = ui.ctx().input(|i| {
            let v = i.viewport();
            (i.pixels_per_point, v.outer_rect, v.inner_rect, v.close_requested())
        });
        if close_requested {
            // Closing with the main window (Windows closes owned windows too): keep it open
            // for next time.
            if app.closing || ui.ctx().input_for(egui::ViewportId::ROOT, |i| i.viewport().close_requested()) {
                if !app.sstv_ui.close_ignored {
                    app.sstv_ui.close_ignored = true;
                    crate::app::journal("SSTV window close during shutdown ignored");
                }
            } else {
                close = true;
            }
        }
        app.sstv_ui.ppp = Some(ppp);
        // (Drawn inside the main window, these are the main window's: not ours to keep.)
        if let (Some(outer), Some(inner), false) = (outer, inner, class == egui::ViewportClass::EmbeddedWindow) {
            let now = [outer.min.x, outer.min.y, inner.width().max(MIN[0]), inner.height().max(MIN[1])];
            let a = &mut app.settings.appearance;
            if a.sstv_window.is_none_or(|old| old.iter().zip(now).any(|(o, n)| (o - n).abs() > 1.0)) {
                a.sstv_window = Some(now);
            }
        }
        if app.sstv_ui.send {
            super::sstv_send::body(app, ui);
        } else {
            body(app, ui);
        }
    });
    if close {
        app.settings.appearance.show_sstv = false;
        app.sstv_ui.closed_at = Some(std::time::Instant::now());
    }
}

fn body(app: &mut App, ui: &mut egui::Ui) {
    let Some(rx) = &app.sstv else { return };
    let mut ctl = None;
    let mut delete = None;
    let (live, rate, level, current, version, gallery, gallery_version, note, raw_key, raw_adj, replaced, buffered, searching, manual, fax_status, fax_busy) = {
        let mut v = rx.view.lock().unwrap();
        let replaced = v.replaced.take();
        (
            v.live,
            v.rate,
            v.level_db,
            v.current.clone(),
            v.version,
            v.gallery.clone(),
            v.gallery_version,
            v.note.clone(),
            v.raw.as_ref().map(|r| r.0),
            v.raw_adj,
            replaced,
            v.buffered_s,
            v.searching,
            v.manual,
            v.fax_status.clone(),
            v.fax_busy,
        )
    };
    let mut rx_sel = app.settings.appearance.sstv_rx;
    let rx_now = app.receiver_for(rx_sel);
    let rx_off = app.radio.connected && app.radio.rx_off(rx_now);
    // The chosen receiver's frequency and mode, for the status line.
    let rx_freq = {
        let (hz, _) = app.rx_vfo_dds(rx_now);
        let mode = if rx_now == 0 { app.radio.mode.clone() } else { app.radio.receiver(rx_now).map(|r| r.mode.clone()).unwrap_or_default() };
        (hz > 0).then(|| format!("{} {mode}", crate::ui::fmt_freq(hz)).trim().to_string())
    };
    let st = &mut app.sstv_ui;
    if let Some((old, new)) = replaced {
        if st.selected == Some(old) {
            st.selected = Some(new);
        }
        if st.adj_for == old {
            st.adj_for = new;
        }
    }
    // A new picture starts with no hand adjustment, smoothed as the settings say; a saved
    // one with what was last set on it.
    let smooth = if app.settings.appearance.sstv_smoothing { 1.0 } else { 0.0 };
    if let Ok(mut v) = rx.view.lock() {
        v.no_smoothing = smooth == 0.0;
    }
    if let Some(k) = raw_key {
        if k != st.adj_for {
            st.adj_for = k;
            st.adj = raw_adj.unwrap_or((0.0, 0.0, smooth));
            st.raw_asked = None;
        }
    }
    if st.selected.is_some_and(|s| !gallery.iter().any(|g| key(g) == s)) {
        st.selected = None;
    }
    let slim = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, BAR_MARGIN_Y));
    let mut mode_name = app.settings.appearance.sstv_mode.clone();
    let mut send = false;
    egui::Panel::top("sstv_top").frame(slim).show(ui, |ui| {
        ui.horizontal(|ui| {
            tabs(ui, &mut send);
            let label = sstv::modes::by_name(&mode_name).map(|m| m.name).unwrap_or("Auto (VIS)");
            egui::ComboBox::from_id_salt("sstv_mode")
                .selected_text(label)
                .width(110.0)
                .show_ui(ui, |ui| {
                    crate::ui::tight_menu(ui);
                    ui.selectable_value(&mut mode_name, String::new(), "Auto (VIS)")
                        .on_hover_text("The mode is read from each picture's VIS header");
                    for m in sstv::MODES {
                        ui.selectable_value(&mut mode_name, m.short.to_string(), m.name);
                    }
                    ui.separator();
                    for m in sstv::modes::FAX_MODES.iter().filter(|m| m.ioc() == 576) {
                        ui.selectable_value(&mut mode_name, m.short.to_string(), format!("WeFax {} LPM", m.lpm()))
                            .on_hover_text("Weather fax at this line rate (120 is the usual). The width (IOC 576 or 288) comes from the start tone.");
                    }
                })
                .response
                .on_hover_text(
                    "Mode to decode in. A chosen SSTV mode also starts a picture without a VIS header, from its sync pulses (e.g. when you tune in late). \
                     Auto also catches WeFax charts by their start tone.",
                );
            if app.tci.is_some() {
                let tip = format!(
                    "Receiver whose audio is decoded{} (receive only: nothing is changed on the radio)",
                    rx_freq.as_ref().map(|f| format!(", now on {f}")).unwrap_or_default()
                );
                crate::ui::rx_combo(ui, "sstv_rx", &app.radio, &mut rx_sel, 40.0).on_hover_text(tip);
            }
            let fax_mode = sstv::modes::by_name(&mode_name).is_some_and(|m| m.is_fax());
            // The status gets what the buttons on the right leave, cut short if need be.
            let status_w = (ui.available_width() - st.right_w - 8.0).max(30.0);
            ui.allocate_ui_with_layout(egui::vec2(status_w, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_max_width(status_w);
                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                if let Some(secs) = manual {
                    ui.label(RichText::new("\u{25cf}").color(Color32::from_rgb(0xd0, 0x40, 0x30)));
                    ui.label(RichText::new(mmss(secs)).strong().monospace())
                        .on_hover_text("Started by hand: decoded from the signal every few seconds, without a header");
                    if let Some(p) = &current {
                        ui.label(RichText::new(p.mode.name).strong());
                        ui.label(RichText::new(format!("{}/{}", p.rows, p.height)).monospace());
                    } else {
                        ui.label(RichText::new("finding the mode…").weak());
                    }
                } else if let Some(p) = current.as_ref().filter(|p| p.mode.is_fax()) {
                    ui.label(RichText::new("\u{25cf}").color(Color32::from_rgb(0x20, 0xa0, 0x40)));
                    let clock = if p.sync_ok > 0.0 { format!("{:+.0} ppm", p.clock_ppm) } else { "no phasing".into() };
                    ui.add(egui::Label::new(RichText::new(format!("{}  {} lines  {clock}", p.mode.name, p.rows)).strong()).truncate()).on_hover_text(
                        "Lines received so far. The ppm is the clock difference measured from the phasing lines (the slant being corrected); \
                         with no phasing the lines start where the receive did: set the shift by hand once the chart is in.",
                    );
                } else if let Some(s) = &fax_status {
                    ui.label(RichText::new("\u{25cf}").color(Color32::from_rgb(0xc0, 0x90, 0x20)));
                    ui.add(egui::Label::new(RichText::new(s).strong()).truncate());
                } else if let Some(p) = &current {
                    ui.label(RichText::new("\u{25cf}").color(Color32::from_rgb(0x20, 0xa0, 0x40)));
                    ui.label(RichText::new(p.mode.name).strong());
                    ui.label(RichText::new(format!("{}/{}", p.rows, p.height)).monospace());
                    ui.label(RichText::new(format!("{:+.0} Hz", p.offset_hz)).monospace().weak()).on_hover_text("Mistuning measured from the VIS header (corrected)");
                    ui.label(RichText::new(format!("{:+.0} ppm", p.clock_ppm)).monospace().weak()).on_hover_text("Sender's clock against ours: the slant that is being corrected");
                    ui.label(RichText::new(format!("sync {:.0}%", p.sync_ok * 100.0)).monospace().weak()).on_hover_text("Lines whose sync pulse was found");
                } else if rx_off {
                    ui.add(egui::Label::new(RichText::new(format!("RX{} is switched off in ExpertSDR", rx_now + 1)).color(ui.visuals().warn_fg_color)).truncate());
                } else if live {
                    ui.label(RichText::new("Listening").strong());
                    let what = if fax_mode {
                        "waiting for a WeFax start tone"
                    } else if mode_name.is_empty() {
                        "waiting for a VIS header or WeFax start tone"
                    } else {
                        "waiting for a VIS header"
                    };
                    let on = rx_freq.as_ref().map(|f| format!("{f} · ")).unwrap_or_default();
                    ui.add(egui::Label::new(RichText::new(format!("{on}{} kHz audio, {what}", rate / 1000)).weak()).truncate());
                } else if app.radio.connected {
                    ui.add(egui::Label::new(RichText::new("No audio from the radio").color(ui.visuals().error_fg_color)).truncate());
                } else {
                    ui.add(egui::Label::new(RichText::new("Radio not connected").color(ui.visuals().error_fg_color)).truncate());
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Seldom used: kept in a small menu so the bar has room.
                ui.menu_button("\u{22ef}", |ui| {
                    crate::ui::tight_menu(ui);
                    if ui.button("Open pictures folder").clicked() {
                        let dir = crate::sstv::folder();
                        let _ = std::fs::create_dir_all(&dir);
                        open_path(&dir);
                        ui.close();
                    }
                    if ui.button("Decode a WAV recording…").clicked() {
                        ui.close();
                        if let Some(p) = rfd::FileDialog::new().add_filter("WAV", &["wav"]).pick_file() {
                            ctl = Some(Ctl::File(p));
                        }
                    }
                })
                .response
                .on_hover_text("More: pictures folder, decode a WAV recording");
                if searching && manual.is_none() {
                    ui.spinner();
                } else if manual.is_none() {
                    let b = ui
                        .add_enabled(buffered >= 10.0, egui::Button::new(format!("Decode last {}", mmss(buffered))).small())
                        .on_hover_text(
                            "Look for a picture in the signal of the last few minutes (always kept while this window is open), even if its header was never heard. \
                             The mode, sync and slant are found from the whole recording; choosing the mode first helps on very weak signals.",
                        )
                        .on_disabled_hover_text("Nothing recorded yet: the signal is kept once audio comes from the radio");
                    if b.clicked() {
                        ctl = Some(Ctl::DecodeBuffer);
                    }
                }
                if manual.is_some() || (fax_busy && current.is_none()) {
                    if ui.small_button("Stop").on_hover_text("End this receive and keep the picture").clicked() {
                        ctl = Some(Ctl::Abort);
                    }
                } else if current.is_none() {
                    let tip = if fax_mode {
                        "Start a chart now without waiting for the start tone (tuned in late). The lines are placed from the phasing if it comes; else set the shift by hand afterwards."
                    } else {
                        "Start receiving now without waiting for a header (weak signal, or tuned in late). Uses the mode chosen on the left, or finds it once a few lines are in."
                    };
                    let b = ui
                        .add_enabled(live, egui::Button::new(RichText::new("\u{25cf} Start").color(Color32::from_rgb(0xd0, 0x40, 0x30))).small())
                        .on_hover_text(tip)
                        .on_disabled_hover_text("No audio from the radio");
                    if b.clicked() {
                        ctl = Some(Ctl::StartRx);
                    }
                }
                let showing = st.selected.is_some() || gallery.first().is_some_and(|g| st.cleared != Some(key(g)));
                if current.is_none() && manual.is_none() && !fax_busy && showing && ui.small_button("Clear").on_hover_text("Clear the screen (received pictures stay in the strip below)").clicked() {
                    st.cleared = gallery.first().map(|g| key(g));
                    st.selected = None;
                }
                if current.is_some() && manual.is_none() && ui.small_button("Stop").on_hover_text("Stop this picture (it is kept)").clicked() {
                    ctl = Some(Ctl::Abort);
                }
                if live {
                    level_meter(ui, level);
                }
                st.right_w = ui.min_rect().width();
            });
        });
    });

    // Gallery strip.
    if st.thumbs_version != gallery_version {
        st.thumbs_version = gallery_version;
        st.thumbs.retain(|k, _| gallery.iter().any(|g| key(g) == *k));
    }
    egui::Panel::bottom("sstv_gallery").frame(slim).show(ui, |ui| {
        if !note.is_empty() {
            ui.label(RichText::new(&note).small().weak());
        }
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                if gallery.is_empty() {
                    ui.label(RichText::new("Received pictures appear here and are saved as PNG.").weak());
                }
                // A few new thumbnails a frame, so opening the window on a full gallery does not stall.
                let mut made = 0;
                for g in &gallery {
                    let k = key(g);
                    let h = THUMB_H;
                    let size = egui::vec2(h * g.pic.width as f32 / g.pic.height.max(1) as f32, h);
                    if !st.thumbs.contains_key(&k) && made < 4 {
                        made += 1;
                        let t = ui.ctx().load_texture(format!("sstv-thumb-{k}"), image(&g.pic, 4 * THUMB_PX, THUMB_PX), TextureOptions::LINEAR);
                        st.thumbs.insert(k, t);
                    }
                    let r = match st.thumbs.get(&k) {
                        Some(tex) => ui.add(egui::Image::new((tex.id(), size)).sense(Sense::click())),
                        None => {
                            ui.ctx().request_repaint();
                            ui.add_sized(size, egui::Label::new(RichText::new("…").weak()).sense(Sense::click()))
                        }
                    };
                    let sel = st.selected == Some(k);
                    if sel {
                        ui.painter().rect_stroke(r.rect.expand(1.0), 2.0, Stroke::new(2.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
                    }
                    let from = g.rx.map(|n| format!("  RX{}", n + 1)).unwrap_or_default();
                    let r = r.on_hover_text(format!("{}{from}  {}", g.pic.mode.name, g.when.format("%d %b %H:%M UTC")));
                    if r.clicked() {
                        st.selected = if sel { None } else { Some(k) };
                    }
                }
            });
        });
    });

    egui::CentralPanel::default().show(ui, |ui| {
        let picked = st.selected.and_then(|s| gallery.iter().find(|g| key(g) == s)).cloned();
        let (shown, pic) = match (&picked, &current) {
            (Some(g), _) => (Shown::Saved(key(g)), Some(g.pic.clone())),
            (None, Some(p)) => (Shown::Live(version), Some(p.clone())),
            (None, None) => match gallery.first().filter(|g| st.cleared != Some(key(g))) {
                Some(g) => (Shown::Saved(key(g)), Some(g.pic.clone())),
                None => (Shown::Live(0), None),
            },
        };
        let Some(pic) = pic else {
            ui.centered_and_justified(|ui| ui.label(RichText::new("Waiting for a picture…").weak()));
            return;
        };
        // One texture, uploaded again only when what it shows changes; a picture still coming
        // in at most 10 times a second.
        let side = ui.ctx().input(|i| i.max_texture_side).min(BIG_PX);
        let now = std::time::Instant::now();
        match &mut st.tex {
            Some((s, _, _)) if *s == shown => {}
            Some((s, t, at)) => {
                let wait = std::time::Duration::from_millis(100).saturating_sub(at.elapsed());
                let both_live = matches!((*s, shown), (Shown::Live(_), Shown::Live(_)));
                if both_live && !wait.is_zero() {
                    ui.ctx().request_repaint_after(wait);
                } else {
                    t.set(image(&pic, side, side), TextureOptions::LINEAR);
                    (*s, *at) = (shown, now);
                }
            }
            None => st.tex = Some((shown, ui.ctx().load_texture("sstv-picture", image(&pic, side, side), TextureOptions::LINEAR), now)),
        }
        let tex = &st.tex.as_ref().unwrap().1;
        // A saved picture on the screen (picked, or the newest): where it is, and Delete.
        let saved = picked.clone().or_else(|| match shown {
            Shown::Saved(k) => gallery.iter().find(|g| key(g) == k).cloned(),
            Shown::Live(_) => None,
        });
        if let Some(g) = &saved {
            ui.horizontal(|ui| {
                let from = g.rx.map(|n| format!("  ·  RX{}", n + 1)).unwrap_or_default();
                ui.label(RichText::new(format!("{}{from}  ·  {}", g.pic.mode.name, g.when.format("%a %d %b %H:%M UTC"))).weak());
                if let Some(f) = &g.file {
                    if ui.small_button("Show file").clicked() {
                        reveal(f);
                    }
                }
                let k = key(g);
                if st.confirm_delete == Some(k) {
                    let yes = ui.small_button(RichText::new("Delete for good").color(ui.visuals().error_fg_color)).on_hover_text("The saved file is deleted and cannot be brought back");
                    if yes.clicked() {
                        delete = Some(k);
                        st.confirm_delete = None;
                        st.selected = None;
                    }
                    if ui.small_button("Keep").clicked() {
                        st.confirm_delete = None;
                    }
                } else if ui.small_button("Delete").on_hover_text("Delete this picture and its saved file").clicked() {
                    st.confirm_delete = Some(k);
                }
                if picked.is_some() && ui.small_button(if current.is_some() { "Back to live" } else { "Close" }).clicked() {
                    st.selected = None;
                }
            });
        }
        // A saved picture without its recording in memory: read it, if one was saved.
        if let (None, Shown::Saved(k)) = (&current, shown) {
            if raw_key != Some(k) && st.raw_asked.is_none_or(|a| a.0 != k) {
                let png = gallery.iter().find(|g| key(g) == k).and_then(|g| g.file.clone());
                let has = png.as_deref().and_then(crate::sstv::raw_file).is_some();
                st.raw_asked = Some((k, has));
                if has {
                    ctl = Some(Ctl::LoadRaw(k, png.unwrap()));
                }
            }
            if raw_key != Some(k) {
                let has = st.raw_asked.is_some_and(|a| a.0 == k && a.1);
                ui.label(
                    RichText::new(if has {
                        "Reading this picture's recording, for slant, shift and smoothing…"
                    } else {
                        "Slant, shift and smoothing need the picture's recording: it is kept for the newest few pictures received since 6 December"
                    })
                    .weak(),
                );
            }
        }
        if current.is_none() && raw_key.is_some() && shown == Shown::Saved(raw_key.unwrap()) {
            ui.horizontal(|ui| {
                let (mut ppm, mut shift, mut nr) = st.adj;
                let w = (pic.width / 4) as f64;
                ui.label(RichText::new("Slant").weak());
                let a = ui.add(egui::Slider::new(&mut ppm, -3000.0..=3000.0).step_by(0.1).fixed_decimals(1).smart_aim(false).drag_value_speed(0.1).suffix(" ppm")).on_hover_text("Straighten the picture by hand (on top of the automatic correction)");
                ui.label(RichText::new("Shift").weak());
                let b = ui.add(egui::Slider::new(&mut shift, -w..=w).step_by(1.0).suffix(" px")).on_hover_text("Move the picture left or right");
                // WeFax charts are not smoothed (fine lines and text are what they carry).
                let c = (!pic.mode.is_fax()).then(|| {
                    ui.label(RichText::new("Smoothing").weak());
                    ui.add(egui::Slider::new(&mut nr, 0.0..=2.0).step_by(0.05).smart_aim(false).custom_formatter(|v, _| match v {
                        0.0 => "off".into(),
                        1.0 => "auto".into(),
                        v => format!("{v:.2}x"),
                    }))
                    .on_hover_text(format!(
                        "Noise smoothing: colour is smoothed much more than brightness, so a weak picture loses its confetti colours.                          Auto (1) is as much as the noise measured in this picture calls for ({:.0}); 0 shows the picture as received.",
                        pic.noise
                    ))
                });
                let reset = (ppm, shift, nr) != (0.0, 0.0, smooth) && ui.small_button("Reset").clicked();
                if reset {
                    (ppm, shift, nr) = (0.0, 0.0, smooth);
                }
                if a.changed() || b.changed() || c.is_some_and(|c| c.changed()) || reset {
                    st.adj = (ppm, shift, nr);
                    ctl = Some(Ctl::Adjust { ppm, shift, nr });
                }
            });
        }
        let avail = ui.available_size();
        let aspect = pic.width as f32 / pic.height as f32;
        let w = avail.x.min(avail.y * aspect).max(10.0);
        let size = egui::vec2(w, w / aspect);
        ui.vertical_centered(|ui| ui.add(egui::Image::new((tex.id(), size))));
    });
    if send {
        app.sstv_ui.send = true;
    }
    // Kept in the settings (saved with them); the stream follows in App::poll_sstv.
    app.settings.appearance.sstv_rx = rx_sel;
    if mode_name != app.settings.appearance.sstv_mode {
        rx.send(Ctl::Mode(sstv::modes::by_name(&mode_name)));
        app.settings.appearance.sstv_mode = mode_name;
    }
    if let Some(c) = ctl {
        rx.send(c);
    }
    if let Some(k) = delete {
        crate::sstv::delete(&rx.view, k);
    }
}

/// Receive | Send switch.
/// One button for the window's two pages: a green RX (receive) that switches to a red TX
/// (send) and back. It only changes the page: nothing goes out until Transmit is pressed.
pub fn tabs(ui: &mut egui::Ui, send: &mut bool) {
    let (text, fill, tip) = if *send {
        ("TX", Color32::from_rgb(0xc0, 0x30, 0x30), "Send page. Click to go back to receiving (RX).")
    } else {
        ("RX", Color32::from_rgb(0x20, 0x90, 0x40), "Receive page. Click for the send page (TX): nothing is sent until you press Transmit there.")
    };
    let b = egui::Button::new(RichText::new(text).strong().color(Color32::WHITE)).fill(fill).min_size(egui::vec2(32.0, 0.0));
    if ui.add(b).on_hover_text(tip).clicked() {
        *send = !*send;
    }
    super::bar_separator(ui, BAR_MARGIN_Y as f32);
}

/// Vertical inner margin of the window's top bar (its dividers run through it, as in the
/// main window).
pub const BAR_MARGIN_Y: i8 = 4;

fn level_meter(ui: &mut egui::Ui, db: f32) {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(60.0, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 2.0, ui.visuals().extreme_bg_color);
    let f = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let c = if db > -3.0 { Color32::from_rgb(0xd0, 0x40, 0x30) } else if db < -45.0 { Color32::from_rgb(0xc0, 0x90, 0x20) } else { Color32::from_rgb(0x30, 0xa0, 0x50) };
    p.rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(r.width() * f, r.height())), 2.0, c);
    resp.on_hover_text(format!("Audio level {db:.0} dBFS"));
}

fn open_path(p: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
}

fn reveal(p: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(p).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
}

/// 95 s as 1:35.
fn mmss(s: f64) -> String {
    let s = s as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    #[test]
    fn scaled_down_by_averaging() {
        let mode = sstv::MODES.iter().find(|m| m.short == "PD120").unwrap();
        let mut p = sstv::Picture::new(mode);
        // Left half white, right half black.
        for y in 0..p.height {
            for x in 0..p.width / 2 {
                let i = (y * p.width + x) * 3;
                p.px[i..i + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        let small = super::image(&p, 4 * super::THUMB_PX, super::THUMB_PX);
        assert_eq!(small.size[1], super::THUMB_PX);
        assert_eq!(small.size[0], (640.0 * super::THUMB_PX as f64 / 496.0).round() as usize);
        assert_eq!(small.pixels[0].r(), 255);
        assert_eq!(small.pixels[small.size[0] - 1].r(), 0);
        // Fits already: as it is.
        assert_eq!(super::image(&p, 4096, 4096).size, [640, 496]);
    }

    #[test]
    fn grey_chart_saves_loads_and_shows_as_before() {
        let mode = sstv::modes::by_name("FAX120").unwrap();
        let mut p = sstv::Picture::new(mode);
        assert!(p.grey);
        p.height = 300;
        p.rows = 300;
        p.px = (0..p.width * p.height).map(|i| ((i % 1810) * 7 + i / 1810 * 3) as u8).collect();
        // The same chart as it was kept before: RGB, r = g = b.
        let mut rgb = p.clone();
        rgb.grey = false;
        rgb.px = p.px.iter().flat_map(|&g| [g; 3]).collect();
        for (w, h) in [(4096, 4096), (4 * super::THUMB_PX, super::THUMB_PX), (800, 600)] {
            let (a, b) = (super::image(&p, w, h), super::image(&rgb, w, h));
            assert_eq!(a.size, b.size);
            assert!(a.pixels == b.pixels, "{w} x {h}");
        }
        let dir = std::env::temp_dir().join(format!("quicklog-greytest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (i, saved) in [&p, &rgb].into_iter().enumerate() {
            let f = dir.join(format!("20261207_02000{i}Z_FAX120.png"));
            crate::sstv::write_png(saved, &f).unwrap();
            let got = crate::sstv::load_png(&f).unwrap();
            // Grey on load either way, and the same pixels.
            assert!(got.pic.grey);
            assert_eq!((got.pic.width, got.pic.height, got.pic.rows), (1810, 300, 300));
            assert!(got.pic.px == p.px);
        }
        // A grey PNG is a third of the bytes to compress: it comes out smaller.
        let len = |i: usize| std::fs::metadata(dir.join(format!("20261207_02000{i}Z_FAX120.png"))).unwrap().len();
        assert!(len(0) < len(1));
        assert_eq!(crate::sstv::load_png(&dir.join("20261207_020000Z_FAX120.png")).unwrap().rx, None);
        // Received from a receiver: its name says which, and it loads as before.
        let f = dir.join("20261207_020010Z_RX3_FAX120.png");
        crate::sstv::write_png(&p, &f).unwrap();
        let got = crate::sstv::load_png(&f).unwrap();
        assert_eq!(got.rx, Some(2));
        assert_eq!(got.when.format("%H%M%S").to_string(), "020010");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

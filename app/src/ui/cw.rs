//! CW keyer bar: macros (F1–F12, then unkeyed buttons), speed, free text. Sends over the same TCI link.

use crate::app::App;
use egui::{Color32, RichText, TextEdit};

pub fn bar(app: &mut App, ui: &mut egui::Ui) {
    super::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("CW").strong());
            // Macro set picker (Default, Contest, POTA ...).
            let mut pick = None;
            egui::ComboBox::from_id_salt("macro_set")
                .selected_text(app.settings.radio.active_set.as_str())
                .width(90.0)
                .show_ui(ui, |ui| {
                    crate::ui::tight_menu(ui);
                    for name in app.settings.radio.set_names() {
                        if ui.selectable_label(name == app.settings.radio.active_set, &name).clicked() {
                            pick = Some(name);
                        }
                    }
                })
                .response
                .on_hover_text("Macro set");
            if let Some(name) = pick {
                app.settings.radio.switch_set(&name);
                let _ = app.settings.save();
            }
            let ready = app.radio.connected;
            let mut fire = None;
            let mut edit = false;
            for (i, m) in app.settings.radio.macros.iter().enumerate() {
                let short: String = if m.label.is_empty() { m.text.chars().take(10).collect() } else { m.label.clone() };
                let label = if i < 12 { format!("F{} {}", i + 1, short.trim()) } else { short.trim().to_string() };
                // Tooltip: the macro as defined, and what it would send right now.
                let hover = format!("Macro:  {}\nSends:  {}", m.text, app.expand_macro(&m.text));
                let b = ui
                    .add_enabled(ready, egui::Button::new(label))
                    .on_hover_text(&hover)
                    .on_disabled_hover_text(format!("{hover}\n\nRadio not connected"));
                if b.clicked() {
                    fire = Some(i);
                }
                b.context_menu(|ui| {
                    if ui.button("Edit macros…").clicked() {
                        edit = true;
                        ui.close();
                    }
                });
            }
            if let Some(i) = fire {
                app.send_macro(i);
            }
            if edit || ui.small_button("Edit").on_hover_text("Edit macros").clicked() {
                app.draft = Some((app.settings.clone(), crate::app::SettingsPage::RadioCw));
            }
            ui.separator();
            let h = ui.spacing().interact_size.y;
            ui.allocate_ui_with_layout(egui::vec2(130.0, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if ui.small_button("−").on_hover_text("Page Down").clicked() {
                    app.set_cw_speed(app.settings.radio.cw_speed_wpm.saturating_sub(1));
                }
                ui.label(RichText::new(format!("{} wpm", app.settings.radio.cw_speed_wpm)).monospace());
                if ui.small_button("+").on_hover_text("Page Up").clicked() {
                    app.set_cw_speed(app.settings.radio.cw_speed_wpm + 1);
                }
            });
            ui.separator();
            if ui.button("Type CW…").on_hover_text("Open a window to type CW to send (Alt+K)").clicked() {
                app.cw_window = true;
                app.cw_window_focus = true;
            }
            let stop = egui::Button::new(RichText::new("Stop").color(if app.radio.cw_busy() { Color32::WHITE } else { ui.visuals().text_color() }))
                .fill(if app.radio.cw_busy() { Color32::from_rgb(0xc0, 0x39, 0x2b) } else { ui.visuals().widgets.inactive.weak_bg_fill });
            if ui.add_enabled(ready, stop).on_hover_text("Esc").clicked() {
                app.stop_cw();
            }
            if !ready {
                ui.label(RichText::new("waiting for radio").small().weak());
            }
        });
    });
}

/// "Type CW" pop-up: Enter sends the line, Esc stops sending (or closes the window when
/// idle). F1-F12 still fire the macros while it's open.
pub fn type_window(app: &mut App, ctx: &egui::Context) {
    if !app.cw_window {
        return;
    }
    let mut open = true;
    let ready = app.radio.connected;
    let screen = ctx.content_rect();
    egui::Window::new("Type CW")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(520.0_f32.min(screen.width() - 40.0))
        .default_pos(egui::pos2(screen.center().x - 260.0, screen.max.y - 260.0))
        .constrain(true)
        .show(ctx, |ui| {
            // what was sent, newest at the bottom
            egui::ScrollArea::vertical().max_height(110.0).stick_to_bottom(true).show(ui, |ui| {
                for l in &app.cw_sent_lines {
                    ui.label(RichText::new(l).monospace().weak());
                }
            });
            let hint = if ready { "Type, Enter to send" } else { "Radio not connected" };
            if let Some(text) = type_field(ui, &mut app.cw_text, &mut app.cw_window_focus, hint) {
                let t = app.expand_macro(&text);
                app.send_cw(t.clone());
                app.cw_sent_lines.push(t);
                if app.cw_sent_lines.len() > 50 {
                    app.cw_sent_lines.remove(0);
                }
            }
            ui.horizontal(|ui| {
                let busy = app.radio.cw_busy();
                ui.label(if busy { RichText::new("\u{25cf} sending").color(Color32::from_rgb(0xd0, 0x30, 0x30)) } else { RichText::new("idle").weak() });
                ui.label(RichText::new(format!("{} wpm", app.settings.radio.cw_speed_wpm)).monospace().weak());
                ui.label(RichText::new("Enter send · Esc stop · F1-F12 macros · {CALL} etc. work").small().weak());
            });
        });
    if !open {
        app.cw_window = false;
    }
}

/// The Type CW line. Returns the typed text (and clears the field) when Enter is pressed in
/// it, with or without a modifier. The field keeps the focus, so the next line can be typed.
fn type_field(ui: &mut egui::Ui, text: &mut String, focus: &mut bool, hint: &str) -> Option<String> {
    let id = egui::Id::unique("cw_type_field");
    // Read before the field handles the key: a plain Enter makes a one-line field give up
    // the focus, and that only shows in lost_focus() on the next frame.
    let had_focus = ui.memory(|m| m.has_focus(id));
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let r = ui.add(TextEdit::singleline(text).id(id).hint_text(hint).font(egui::FontId::monospace(18.0)).desired_width(f32::INFINITY));
    // Focus the field when the window opens (and whenever nothing has focus).
    if *focus || (!r.has_focus() && ui.memory(|m| m.focused()).is_none()) {
        r.request_focus();
        *focus = false;
    }
    if !(had_focus && enter) {
        return None;
    }
    r.request_focus();
    let line = text.trim().to_string();
    text.clear();
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Type a line, then press Enter (plain, then with Ctrl, then with Cmd): each sends.
    #[test]
    fn enter_sends_typed_line() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        let mut focus = true;
        let mut sent = Vec::new();
        let frame = |events: Vec<egui::Event>, sent: &mut Vec<String>, text: &mut String, focus: &mut bool| {
            let input = egui::RawInput { events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                if let Some(t) = type_field(ui, text, focus, "") {
                    sent.push(t);
                }
            });
            out.textures_delta.clear();
        };
        let key = |modifiers| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers };
        frame(vec![], &mut sent, &mut text, &mut focus);
        for (word, m) in [("CQ", egui::Modifiers::NONE), ("TEST", egui::Modifiers::CTRL), ("DE", egui::Modifiers::COMMAND), ("K", egui::Modifiers::NONE)] {
            frame(vec![egui::Event::Text(word.into())], &mut sent, &mut text, &mut focus);
            assert_eq!(text, word);
            frame(vec![key(m)], &mut sent, &mut text, &mut focus);
            assert!(text.is_empty(), "{word}: field cleared");
            frame(vec![], &mut sent, &mut text, &mut focus);
        }
        assert_eq!(sent, ["CQ", "TEST", "DE", "K"]);
        // Enter on an empty field sends nothing.
        frame(vec![key(egui::Modifiers::NONE)], &mut sent, &mut text, &mut focus);
        assert_eq!(sent.len(), 4);
    }
}

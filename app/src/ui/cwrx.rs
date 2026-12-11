//! CW decoder panel: a thin spectrum strip around the VFO (click a signal to copy it,
//! double-click to follow the VFO again), the decoded text (click a callsign to put it in
//! the entry form; our own sending, decoded too, in its own colour or left out), and speed
//! and SNR.

use crate::app::App;
use crate::cwrx::{Ctl, STRIP_HZ};
use crate::settings::OwnText;
use cwdecode::present::Shown;
use egui::{Color32, RichText, Sense, Stroke};

pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    let Some(rx) = &app.cwrx else {
        super::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("CW decode").strong());
                if app.radio.connected {
                    ui.label(RichText::new("starting…").weak());
                } else {
                    ui.label(RichText::new("waiting for the radio").color(ui.visuals().error_fg_color));
                }
            });
        });
        return;
    };
    let v = rx.snapshot();
    let mut ctl = None;
    let mut picked = None;
    let mut centre = false;
    let mut rx_sel = app.settings.appearance.cw_decoder_rx;
    let rx_now = app.receiver_for(rx_sel);
    let rx_off = app.radio.rx_off(rx_now);
    let mine = app.settings.station.callsign.trim().to_ascii_uppercase();
    let working = app.entry.call.trim().to_ascii_uppercase();
    let hide_own = app.settings.appearance.cw_decoder_own == OwnText::Hide;
    let correct = app.settings.appearance.cw_decoder_correct;
    // Calls known to exist split off what runs into them (`9v1zvde` → `9v1zv de`).
    let scp = &app.scp;
    let known_call = |c: &str| (!mine.is_empty() && c == mine) || (!working.is_empty() && c == working) || scp.contains(c);
    let spacer_id = ui.scope_id().with("cwrx_spacer");
    let mut spacer: cwdecode::words::Spacer = ui.data_mut(|d| d.get_temp(spacer_id)).unwrap_or_default();
    super::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("CW decode").strong());
            if app.radio.receivers() > 1 {
                crate::ui::rx_combo(ui, "cw_rx", &app.radio, &mut rx_sel, 40.0)
                    .on_hover_text("Receiver whose I/Q is decoded, at its VFO A (receive only: nothing is changed on the radio)");
            }
            if rx.paused.load(std::sync::atomic::Ordering::Relaxed) {
                ui.label(RichText::new("paused while an SSTV picture comes in").weak());
            } else if rx_off {
                ui.label(RichText::new(format!("RX{} is switched off in ExpertSDR", rx_now + 1)).color(ui.visuals().warn_fg_color));
            } else if !v.live {
                ui.label(RichText::new("no I/Q from the radio").color(ui.visuals().error_fg_color));
            } else if v.out_of_span {
                let span_khz = v.rate as f64 / 2000.0;
                ui.label(RichText::new("VFO is outside the I/Q span").color(ui.visuals().warn_fg_color)).on_hover_text(format!(
                    "ExpertSDR sends I/Q only for the panorama centre ± {span_khz:.0} kHz ({:.3} MHz, I/Q rate {} kHz).                      Centre the panorama on the VFO, or raise the I/Q sample rate in ExpertSDR.",
                    v.dds_hz as f64 / 1e6,
                    v.rate / 1000
                ));
                // Only RX1's panorama is ever moved.
                if rx_now == 0 && ui.small_button("Centre panorama").on_hover_text("Move the panorama centre to the VFO (receive only)").clicked() {
                    centre = true;
                }
            } else if v.target_hz.is_some() && !v.signal {
                // Speed and SNR measured on noise mean nothing.
                ui.label(RichText::new("-- WPM").monospace().weak());
                ui.label(RichText::new(" -- dB").monospace().weak()).on_hover_text("No signal standing out from the noise around it");
            } else if v.target_hz.is_some() {
                ui.label(RichText::new(format!("{:>2.0} WPM", v.wpm.clamp(1.0, 99.0))).monospace());
                ui.label(RichText::new(format!("{:>3.0} dB", v.snr_db.clamp(-9.0, 99.0))).monospace().weak())
                    .on_hover_text("Signal-to-noise in the decoder's filter");
            }
            if let Some(t) = v.target_hz {
                let khz = t / 1000.0;
                ui.label(RichText::new(format!("{khz:.2}")).monospace().weak());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Clear").clicked() {
                    ctl = Some(Ctl::Clear);
                }
                let follow = !v.locked;
                let hint = if follow { "On: copying the strongest signal near the VFO. Click to hold this signal." } else { "Off: holding one signal. Click to follow the VFO." };
                if ui.add(egui::Button::new(RichText::new("Follow VFO").small()).selected(follow)).on_hover_text(hint).clicked() {
                    ctl = Some(if follow {
                        match v.target_hz { Some(t) => Ctl::Lock(t), None => Ctl::Follow }
                    } else {
                        Ctl::Follow
                    });
                }
            });
        });

        // Spectrum strip.
        let w = ui.available_width();
        let h = 26.0;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
        let p = ui.painter_at(rect);
        let dark = ui.visuals().dark_mode;
        p.rect_filled(rect, 3.0, if dark { Color32::from_gray(18) } else { Color32::from_gray(236) });
        let n = v.strip.len().max(1);
        let col_w = w / n as f32;
        for (i, db) in v.strip.iter().enumerate() {
            let x = rect.left() + i as f32 * col_w;
            let k = ((db - 3.0) / 24.0).clamp(0.0, 1.0);
            if k <= 0.0 {
                continue;
            }
            let top = rect.bottom() - k * h;
            let c = heat(k, dark);
            p.rect_filled(egui::Rect::from_min_max(egui::pos2(x, top), egui::pos2(x + col_w + 0.5, rect.bottom())), 0.0, c);
        }
        let x_of = |hz: f64| rect.left() + ((hz - v.vfo_hz as f64 + STRIP_HZ) / (2.0 * STRIP_HZ)) as f32 * w;
        // VFO.
        let xv = x_of(v.vfo_hz as f64);
        p.line_segment([egui::pos2(xv, rect.top()), egui::pos2(xv, rect.bottom())], Stroke::new(1.0, ui.visuals().weak_text_color()));
        // The signal being copied.
        if let Some(t) = v.target_hz {
            let xt = x_of(t);
            let c = crate::theme::ACCENT;
            p.line_segment([egui::pos2(xt, rect.top()), egui::pos2(xt, rect.bottom())], Stroke::new(2.0, c));
        }
        if resp.double_clicked() {
            ctl = Some(Ctl::Follow);
        } else if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let hz = v.vfo_hz as f64 - STRIP_HZ + ((pos.x - rect.left()) / w) as f64 * 2.0 * STRIP_HZ;
                ctl = Some(Ctl::Lock(hz));
            }
        }
        resp.on_hover_text("Click a signal to copy it; double-click to follow the VFO");

        // Text: earlier signals dimmed, the current one with unsure characters dimmed.
        let count = v.lines.len();
        let mut shown: Vec<Vec<(char, Shown)>> = Vec::new();
        for (li, line) in v.lines.iter().enumerate().skip(count.saturating_sub(2)) {
            let line = if hide_own { without_own(line) } else { line.clone() };
            // Guessed lost dits and dahs stay only where they make a word, call or Q-code.
            let line = cwdecode::present::lost_elements(&line, &known_call);
            // Spaced into words; the line still coming in keeps the spaces it has shown.
            let open = v.open && li + 1 == count;
            let mut line = if open { spacer.split(&line, true, &known_call) } else { cwdecode::words::split_words(&line, &known_call) };
            cwdecode::present::sign_off_dits(&mut line);
            shown.push(line);
        }
        // Calls worth correcting a garbled one to: ours, the one in the entry, and calls
        // copied twice.
        let mut calls = cwdecode::context::repeated_calls(&shown);
        calls.extend([mine.clone(), working.clone()].into_iter().filter(|c| !c.is_empty()));
        let n = shown.len();
        for (k, line) in shown.into_iter().enumerate() {
            let li = count - n + k;
            // A callsign counts if its country is known; ours is not worth clicking.
            let known = |c: &str| c != mine && app.cty.lookup(c).is_some();
            let (line, fixed) = if correct { cwdecode::context::correct(&line, &calls, &known_call) } else { (line, Vec::new()) };
            if let Some(c) = text_line(ui, &line, li + 1 == count, li, &known, &fixed) {
                picked = Some(c);
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(spacer_id, spacer));
    // Kept in the settings; the I/Q stream follows in App::poll_cwrx.
    app.settings.appearance.cw_decoder_rx = rx_sel;
    if let Some(c) = ctl {
        if let Some(rx) = &app.cwrx {
            rx.send(c);
        }
    }
    if centre && rx_now == 0 && app.radio.vfo_a_hz > 0 {
        if let Some(t) = &app.tci {
            t.send(radio::tci::Command::SetDds(app.radio.vfo_a_hz));
        }
    }
    if let Some(c) = picked {
        if c != app.entry.call.trim() {
            app.entry.call = c;
            app.on_call_changed();
        }
        app.entry.focus_call = true;
    }
}

/// The line with what we sent left out: a single space where it was.
fn without_own(line: &[(char, Shown)]) -> Vec<(char, Shown)> {
    let mut out: Vec<(char, Shown)> = Vec::with_capacity(line.len());
    for &(c, s) in line {
        let c = if s.tx { ' ' } else { c };
        if c == ' ' && out.last().is_none_or(|l| l.0 == ' ') {
            continue;
        }
        out.push((c, Shown { tx: false, ..s }));
    }
    out
}

/// Our own sending: a muted blue, apart from the greys (unsure) and the text colour.
fn own_color(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(110, 170, 225) } else { Color32::from_rgb(35, 100, 165) }
}

/// A letter made by guessing a lost dit or dah: amber, apart from our blue and the greys.
fn guess_color(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(235, 175, 70) } else { Color32::from_rgb(180, 105, 0) }
}

/// One line of decoded text. Returns the callsign clicked on, if any.
/// `fixed`: words corrected from context (their span in `line`, and what was heard).
fn text_line(ui: &mut egui::Ui, line: &[(char, Shown)], current: bool, salt: usize, known_call: &dyn Fn(&str) -> bool, fixed: &[(usize, usize, String)]) -> Option<String> {
    let w = ui.available_width();
    let font = egui::FontId::monospace(ui.style().text_styles.get(&egui::TextStyle::Body).map_or(14.0, |f| f.size) + 1.0);
    let strong = ui.visuals().strong_text_color();
    let weak = ui.visuals().weak_text_color();
    let mid = ui.visuals().text_color();
    let own = own_color(ui.visuals().dark_mode);
    let own_weak = own.gamma_multiply(0.6);
    let guess = guess_color(ui.visuals().dark_mode);
    let mut job = egui::text::LayoutJob::default();
    // Keep the end of the line in view.
    let max = ((w / (font.size * 0.6)) as usize).saturating_sub(2);
    let start = line.len().saturating_sub(max);
    // Prosigns come out as their letters with a bar over them.
    let mut bars: Vec<(usize, usize)> = Vec::new();
    // Where each character of the line starts in the drawn text.
    let mut at: Vec<usize> = Vec::new();
    let mut n = 0;
    for &(c, Shown { q, tx, guess: guessed, .. }) in &line[start..] {
        let color = match (tx, current && q >= 1.0) {
            (true, true) => own,
            (true, false) => own_weak,
            _ if guessed && current => guess,
            _ if guessed => guess.gamma_multiply(0.6),
            _ if !current || q < 1.0 => weak,
            _ if q < 3.0 => mid,
            _ => strong,
        };
        let text = match cwdecode::morse::prosign(c) {
            Some(p) => {
                bars.push((n, n + p.len()));
                p.to_string()
            }
            None => c.to_ascii_uppercase().to_string(),
        };
        at.push(n);
        n += text.chars().count();
        job.append(&text, 0.0, egui::TextFormat { font_id: font.clone(), color, ..Default::default() });
    }
    at.push(n);
    if job.text.is_empty() {
        job.append(" ", 0.0, egui::TextFormat { font_id: font.clone(), color: weak, ..Default::default() });
    }
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    let x_of = |n: usize| rect.min.x + galley.pos_from_cursor(egui::text::CCursor::new(n)).min.x;
    for &(a, b) in &bars {
        let y = rect.min.y + galley.pos_from_cursor(egui::text::CCursor::new(a)).min.y + 1.0;
        let col = if current { mid } else { weak };
        ui.painter().hline((x_of(a) + 1.0)..=(x_of(b) - 1.0), y, Stroke::new(1.0, col));
    }
    // Callsigns are underlined and clickable (not in what we sent). A call cut off at the
    // left edge still gives the whole call.
    let mut picked = None;
    let mut seen: Vec<String> = Vec::new();
    for (a, b, call) in cwdecode::words::find_calls(line) {
        if b <= start || !known_call(&call) || line[a..b].iter().any(|c| c.1.tx) {
            continue;
        }
        let (x0, x1) = (x_of(at[a.max(start) - start]), x_of(at[b - start]));
        let r = egui::Rect::from_min_max(egui::pos2(x0, rect.min.y), egui::pos2(x1, rect.max.y));
        // The id goes with the call, not its place: the text keeps moving while it is clicked.
        let nth = seen.iter().filter(|c| **c == call).count();
        let resp = ui.interact(r, ui.scope_id().with(("cwrx_call", salt, &call, nth)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let col = if resp.hovered() { crate::theme::ACCENT } else { weak };
        ui.painter().hline(x0..=x1, rect.max.y - 1.0, Stroke::new(1.0, col));
        if resp.on_hover_text(format!("Put {call} in the Callsign field")).clicked() {
            picked = Some(call.clone());
        }
        seen.push(call);
    }
    // A corrected word tells what was heard.
    for (i, (a, b, heard)) in fixed.iter().enumerate() {
        if *b <= start {
            continue;
        }
        let (x0, x1) = (x_of(at[(*a).max(start) - start]), x_of(at[*b - start]));
        let r = egui::Rect::from_min_max(egui::pos2(x0, rect.min.y), egui::pos2(x1, rect.max.y));
        ui.interact(r, ui.scope_id().with(("cwrx_fixed", salt, i, heard)), Sense::hover()).on_hover_text(format!("Heard as {}", heard.to_ascii_uppercase()));
    }
    ui.painter().galley(rect.min, galley, mid);
    picked
}

fn heat(k: f32, dark: bool) -> Color32 {
    // Quiet blue to accent orange as the signal rises above the noise.
    let (a, b) = if dark { ([40.0, 70.0, 140.0], [255.0, 170.0, 60.0]) } else { ([120.0, 150.0, 210.0], [230.0, 120.0, 20.0]) };
    let m = |i: usize| (a[i] + (b[i] - a[i]) * k) as u8;
    Color32::from_rgb(m(0), m(1), m(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Click at each x along a line of text and count what was picked.
    fn clicks(line: &[(char, Shown)]) -> std::collections::BTreeMap<String, usize> {
        let ctx = egui::Context::default();
        let size = egui::vec2(400.0, 100.0);
        let mut got = std::collections::BTreeMap::new();
        let mut t = 0.0;
        for x in (2..160).step_by(4) {
            let pos = egui::pos2(x as f32, 8.0);
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)]] {
                t += 0.2; // a press held longer than 0.8 s is not a click
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), time: Some(t), events, ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    if let Some(c) = text_line(ui, line, true, 0, &|c| c.starts_with("YB") || c.starts_with("G0"), &[]) {
                        *got.entry(c).or_insert(0) += 1;
                    }
                });
                out.textures_delta.clear();
            }
        }
        got
    }

    /// `text`, with the characters under `^` in `sent` keyed while we transmitted.
    fn line(text: &str, sent: &str) -> Vec<(char, Shown)> {
        let mut sent = sent.chars();
        text.chars().map(|c| (c, Shown { q: 5.0, tx: sent.next() == Some('^'), ..Default::default() })).collect()
    }

    #[test]
    fn clicking_a_callsign_picks_it() {
        let got = clicks(&line("cq de yb1jcd k", ""));
        assert_eq!(got.keys().collect::<Vec<_>>(), ["YB1JCD"]);
        // Only the call itself reacts, not the rest of the line.
        assert!((8..20).contains(&got["YB1JCD"]), "{got:?}");
    }

    #[test]
    fn a_call_split_out_of_a_run_is_clickable() {
        let run = cwdecode::words::split_words(&line("cqcqdeyb1jcdk", ""), &|_| false);
        assert_eq!(run.iter().map(|c| c.0).collect::<String>(), "cq cq de yb1jcd k");
        assert_eq!(clicks(&run).keys().collect::<Vec<_>>(), ["YB1JCD"]);
    }

    #[test]
    fn calls_we_sent_are_not_clickable() {
        let got = clicks(&line("yb1jcd de g0abc k", "^^^^^^^^^"));
        assert_eq!(got.keys().collect::<Vec<_>>(), ["G0ABC"]);
    }

    #[test]
    fn own_text_hidden() {
        let text = |l: Vec<(char, Shown)>| without_own(&l).iter().map(|c| c.0).collect::<String>();
        assert_eq!(text(line("tnx 5nn tu r gm ur 579", "^^^^^^^^^^^")), "r gm ur 579");
        assert_eq!(text(line("ga om tu de g0abc k", "      ^^^^^^^^^^^^^")), "ga om ");
        assert_eq!(text(line("cq de yb1jcd k", "")), "cq de yb1jcd k");
    }
}

//! Look and feel: a calm modern style on top of egui's light/dark themes.

use crate::settings::{Appearance, FontChoice, ThemeChoice};
use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Theme, ThemePreference, Visuals};

pub const ACCENT: Color32 = Color32::from_rgb(0x2f, 0x7d, 0xf6);

pub fn need_color(n: logcore::worked::Need, dark: bool) -> Color32 {
    use logcore::worked::Need::*;
    match (n, dark) {
        (NewEntity, _) => Color32::from_rgb(0xe5, 0x3e, 0x3e),
        (NewBand, _) => Color32::from_rgb(0xf0, 0x8c, 0x1a),
        (NewMode, _) => Color32::from_rgb(0xd6, 0xa1, 0x00),
        (Unconfirmed, true) => Color32::from_rgb(0x9a, 0x7c, 0xf0),
        (Unconfirmed, false) => Color32::from_rgb(0x6b, 0x4f, 0xd8),
        (NewCall, true) => Color32::from_rgb(0x4c, 0xc3, 0x8a),
        (NewCall, false) => Color32::from_rgb(0x1f, 0x8f, 0x5a),
        // Worked before: a strong blue, distinct from the other need colours.
        (Dupe, true) => Color32::from_rgb(0x2f, 0x7d, 0xf6),
        (Dupe, false) => Color32::from_rgb(0x1d, 0x5f, 0xd0),
        (Unknown, _) => Color32::GRAY,
    }
}

fn polish(v: &mut Visuals) {
    let r = CornerRadius::same(6);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.widgets.noninteractive.corner_radius = r;
    v.widgets.inactive.corner_radius = r;
    v.widgets.hovered.corner_radius = r;
    v.widgets.active.corner_radius = r;
    v.widgets.open.corner_radius = r;
    v.selection.bg_fill = ACCENT.gamma_multiply(if v.dark_mode { 0.55 } else { 0.35 });
    v.selection.stroke = Stroke::new(1.0, if v.dark_mode { Color32::WHITE } else { Color32::BLACK });
    v.hyperlink_color = ACCENT;
    v.striped = true;
    if v.dark_mode {
        v.panel_fill = Color32::from_rgb(0x1b, 0x1d, 0x22);
        v.window_fill = Color32::from_rgb(0x22, 0x25, 0x2b);
        v.extreme_bg_color = Color32::from_rgb(0x13, 0x15, 0x19);
        v.faint_bg_color = Color32::from_rgb(0x24, 0x27, 0x2e);
    } else {
        v.panel_fill = Color32::from_rgb(0xf6, 0xf7, 0xf9);
        v.window_fill = Color32::WHITE;
        v.extreme_bg_color = Color32::from_rgb(0xf0, 0xf2, 0xf6);
        v.faint_bg_color = Color32::from_rgb(0xf3, 0xf5, 0xf8);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0xd5, 0xd9, 0xe0));
    }
}

pub fn install(ctx: &egui::Context) {
    let mut dark = Visuals::dark();
    polish(&mut dark);
    let mut light = Visuals::light();
    polish(&mut light);
    ctx.set_visuals_of(Theme::Dark, dark);
    ctx.set_visuals_of(Theme::Light, light);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 3.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 24.0;
    });
    set_text_sizes(ctx, 0.0);
}

/// The design sizes, plus `delta` points (the Appearance font-size setting).
fn set_text_sizes(ctx: &egui::Context, delta: f32) {
    let d = delta.clamp(-4.0, 6.0);
    ctx.all_styles_mut(|s| {
        // Controls follow the text size, so smaller text also means slimmer rows and bars.
        s.spacing.interact_size.y = 24.0 + d;
        s.text_styles.insert(TextStyle::Body, FontId::new(14.0 + d, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.0 + d, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(11.5 + d, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Heading, FontId::new(19.0 + d, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.5 + d, FontFamily::Monospace));
    });
}

/// Candidate files for a font choice, first one found wins: (path, index in a .ttc).
fn font_files(f: FontChoice) -> &'static [(&'static str, u32)] {
    #[cfg(target_os = "macos")]
    return match f {
        FontChoice::Standard => &[],
        FontChoice::System => &[("/System/Library/Fonts/SFNS.ttf", 0)],
        FontChoice::Narrow => &[("/System/Library/Fonts/Supplemental/Arial Narrow.ttf", 0)],
        FontChoice::Compact => &[("/System/Library/Fonts/Avenir Next Condensed.ttc", 7)], // face 7 = Condensed Regular
    };
    #[cfg(windows)]
    return match f {
        FontChoice::Standard => &[],
        FontChoice::System => &[(r"C:\Windows\Fonts\segoeui.ttf", 0)],
        FontChoice::Narrow => &[(r"C:\Windows\Fonts\ARIALN.TTF", 0), (r"C:\Windows\Fonts\arialn.ttf", 0)],
        FontChoice::Compact => &[(r"C:\Windows\Fonts\bahnschrift.ttf", 0)],
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = f;
        &[]
    }
}

/// Is this font available here? (Standard always is.)
pub fn font_available(f: FontChoice) -> bool {
    f == FontChoice::Standard || font_files(f).iter().any(|(p, _)| std::path::Path::new(p).exists())
}

fn set_font(ctx: &egui::Context, f: FontChoice) {
    let mut defs = egui::FontDefinitions::default();
    if let Some((bytes, index)) = font_files(f).iter().find_map(|(p, i)| std::fs::read(p).ok().map(|b| (b, *i))) {
        let mut data = egui::FontData::from_owned(bytes);
        data.index = index;
        defs.font_data.insert("ui".into(), std::sync::Arc::new(data));
        // First choice for normal text; egui's own fonts stay behind it for symbols it lacks.
        defs.families.entry(FontFamily::Proportional).or_default().insert(0, "ui".into());
    }
    ctx.set_fonts(defs);
}

pub fn apply(ctx: &egui::Context, a: &Appearance) {
    ctx.set_theme(match a.theme {
        ThemeChoice::System => ThemePreference::System,
        ThemeChoice::Light => ThemePreference::Light,
        ThemeChoice::Dark => ThemePreference::Dark,
    });
    ctx.set_zoom_factor(a.zoom.clamp(0.6, 2.5));
    // Fonts and sizes only when they change (loading a font file isn't free).
    let id = egui::Id::unique("applied_font");
    let now = (a.font, a.font_size_delta);
    if ctx.data(|d| d.get_temp::<(FontChoice, f32)>(id)) != Some(now) {
        set_font(ctx, a.font);
        set_text_sizes(ctx, a.font_size_delta);
        ctx.data_mut(|d| d.insert_temp(id, now));
    }
}

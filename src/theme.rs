use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub const BG: Color32 = Color32::from_rgb(22, 20, 27);
pub const PANEL: Color32 = Color32::from_rgb(30, 27, 37);
pub const CARD: Color32 = Color32::from_rgb(39, 35, 48);
pub const BORDER: Color32 = Color32::from_rgb(58, 52, 70);
pub const TEXT: Color32 = Color32::from_rgb(232, 228, 238);
pub const DIM: Color32 = Color32::from_rgb(150, 142, 164);
pub const ACCENT: Color32 = Color32::from_rgb(170, 140, 255);
pub const GOOD: Color32 = Color32::from_rgb(98, 214, 132);
pub const BAD: Color32 = Color32::from_rgb(255, 112, 112);
pub const WARN: Color32 = Color32::from_rgb(255, 196, 92);
/// The player you're comparing with.
pub const THEM: Color32 = Color32::from_rgb(255, 150, 70);

/// Ranked Cards' percentile colours: grey, pale, blue, green, bright blue, gold.
pub fn percentile_colour(p: f64) -> Color32 {
    match p {
        p if p < 0.3 => Color32::from_rgb(136, 136, 136),
        p if p < 0.5 => Color32::from_rgb(179, 196, 201),
        p if p < 0.7 => Color32::from_rgb(134, 184, 219),
        p if p < 0.9 => Color32::from_rgb(80, 254, 80),
        p if p < 0.95 => Color32::from_rgb(63, 130, 255),
        _ => Color32::from_rgb(255, 215, 0),
    }
}

pub fn split_colour(i: usize) -> Color32 {
    const C: [Color32; 7] = [
        Color32::from_rgb(110, 190, 90),  // overworld
        Color32::from_rgb(200, 70, 60),   // nether
        Color32::from_rgb(230, 180, 60),  // bastion
        Color32::from_rgb(140, 50, 70),   // fortress
        Color32::from_rgb(90, 160, 220),  // blind
        Color32::from_rgb(120, 200, 180), // stronghold
        Color32::from_rgb(190, 150, 230), // end
    ];
    C[i % 7]
}

pub fn tier_colour(t: crate::stats::Tier) -> Color32 {
    use crate::stats::Tier::*;
    match t {
        Coal => Color32::from_rgb(143, 143, 143),
        Iron => Color32::from_rgb(189, 189, 189),
        Gold => Color32::from_rgb(250, 212, 61),
        Emerald => Color32::from_rgb(48, 232, 88),
        Diamond => Color32::from_rgb(55, 220, 221),
        Netherite => Color32::from_rgb(160, 120, 140),
    }
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.extreme_bg_color = Color32::from_rgb(18, 16, 22);
        v.faint_bg_color = Color32::from_rgb(34, 31, 42);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = Color32::from_rgb(74, 60, 120);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = ACCENT;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(6);
        }
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.inactive.bg_fill = CARD;
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 46, 64);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(74, 60, 120);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.interact_size.y = 26.0;
    });
}

/// Segoe UI from C:\Windows\Fonts when it's there.
pub fn fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    use std::sync::Arc;
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join("Fonts");
    let mut defs = FontDefinitions::default();
    for (name, file) in [("segoe-sb", "seguisb.ttf"), ("segoe", "segoeui.ttf")] {
        if let Ok(b) = std::fs::read(dir.join(file)) {
            defs.font_data.insert(name.into(), Arc::new(FontData::from_owned(b)));
        }
    }
    if defs.font_data.contains_key("segoe") {
        defs.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    if defs.font_data.contains_key("segoe-sb") {
        defs.families.insert(FontFamily::Name("bold".into()), vec!["segoe-sb".into(), "segoe".into()]);
    } else {
        let p = defs.families[&FontFamily::Proportional].clone();
        defs.families.insert(FontFamily::Name("bold".into()), p);
    }
    // symbols Segoe UI lacks (★ ☆ ✕), from Segoe UI Symbol
    if let Ok(b) = std::fs::read(dir.join("seguisym.ttf")) {
        defs.font_data.insert("symbols".into(), Arc::new(FontData::from_owned(b)));
        for fam in [FontFamily::Proportional, FontFamily::Name("bold".into())] {
            defs.families.entry(fam).or_default().push("symbols".into());
        }
    }
    ctx.set_fonts(defs);
}

pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("bold".into()))
}

//! Colors, spacing and the few custom widgets. Graphite surfaces, one copper accent.

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};

pub const BG: Color32 = Color32::from_rgb(18, 19, 22);
pub const PANEL: Color32 = Color32::from_rgb(26, 28, 32);
pub const RAISED: Color32 = Color32::from_rgb(36, 39, 45);
pub const LINE: Color32 = Color32::from_rgb(50, 54, 62);
pub const TEXT: Color32 = Color32::from_rgb(236, 232, 227);
pub const ACCENT: Color32 = Color32::from_rgb(232, 112, 42);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    // Use the Windows UI font when present; egui's bundled font is the fallback.
    if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(bytes).into());
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
        ctx.set_fonts(fonts);
    }
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.widgets.active.bg_stroke = Stroke::new(2.0_f32, ACCENT);
        v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(110) };
        v.window_fill = PANEL;
        v.extreme_bg_color = PANEL;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.window_corner_radius = CornerRadius::same(12);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        v.widgets.noninteractive.fg_stroke.color = TEXT;
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.corner_radius = CornerRadius::same(7);
        }
        v.widgets.inactive.weak_bg_fill = RAISED;
        v.widgets.inactive.bg_fill = RAISED;
        v.widgets.hovered.weak_bg_fill = LINE;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    });
}

pub fn side(fill: Color32) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(Margin::same(16))
}

pub fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(24.0).strong());
}

/// The one filled button on a view.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::BLACK).strong()).fill(ACCENT)
}

/// Placeholder art with a soft top highlight, until real thumbnails exist.
pub fn art(ui: &egui::Ui, rect: egui::Rect, base: Color32, label: &str) {
    let p = ui.painter();
    p.rect_filled(rect, 8.0, base);
    let top = rect.with_max_y(rect.center().y);
    p.rect_filled(top, 8.0, Color32::from_white_alpha(10));
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(15.0),
        TEXT,
    );
}

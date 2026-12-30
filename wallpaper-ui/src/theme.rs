//! Colors, spacing and the few custom widgets. Graphite surfaces, one copper accent.

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};

pub const BG: Color32 = Color32::from_rgb(22, 24, 28);
pub const PANEL: Color32 = Color32::from_rgb(29, 32, 37);
pub const RAISED: Color32 = Color32::from_rgb(40, 44, 51);
pub const LINE: Color32 = Color32::from_rgb(54, 59, 68);
pub const TEXT: Color32 = Color32::from_rgb(232, 234, 237);
pub const ACCENT: Color32 = Color32::from_rgb(212, 112, 62);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        let v = &mut style.visuals;
        v.panel_fill = BG;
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

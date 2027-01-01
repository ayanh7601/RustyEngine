//! "Sunrise": tangerine on airy whites, or on deep indigo.

use crate::config::ThemeChoice;
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, RichText, Stroke};

pub const ACCENT: Color32 = Color32::from_rgb(255, 106, 43);

pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn palette(dark: bool) -> Palette {
    let [bg, surface, line, text, muted] = if dark {
        [0x15172B, 0x1F2240, 0x343865, 0xF0F1FB, 0xA3A7C8]
    } else {
        [0xF5F7FC, 0xFFFFFF, 0xDDE1EF, 0x181B30, 0x646985]
    }
    .map(rgb);
    Palette {
        bg,
        surface,
        line,
        text,
        muted,
    }
}

pub fn colors(ui: &egui::Ui) -> Palette {
    palette(ui.visuals().dark_mode)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut heavy = fonts.families[&FontFamily::Proportional].clone();
    for (name, file, is_bold) in [
        ("segoe", "segoeui.ttf", false),
        ("semibold", "seguisb.ttf", true),
    ] {
        let Ok(bytes) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) else {
            continue;
        };
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_owned(bytes).into());
        if is_bold {
            heavy.insert(0, name.into());
        } else if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
            family.insert(0, name.into());
        }
    }
    fonts
        .families
        .insert(FontFamily::Name("bold".into()), heavy);
    ctx.set_fonts(fonts);

    for (theme, dark) in [(egui::Theme::Light, false), (egui::Theme::Dark, true)] {
        let c = palette(dark);
        ctx.style_mut_of(theme, |style| {
            style.spacing.item_spacing = egui::vec2(10.0, 10.0);
            style.spacing.button_padding = egui::vec2(14.0, 7.0);
            style.spacing.interact_size.y = 32.0;
            let v = &mut style.visuals;
            v.panel_fill = c.bg;
            v.window_fill = c.surface;
            v.extreme_bg_color = c.bg;
            v.window_stroke = Stroke::new(1.0_f32, c.line);
            v.window_corner_radius = CornerRadius::same(16);
            v.override_text_color = Some(c.text);
            v.selection.bg_fill = ACCENT.gamma_multiply(0.25);
            v.selection.stroke = Stroke::new(1.5_f32, ACCENT);
            v.hyperlink_color = ACCENT;
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.line);
            for w in [
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
            ] {
                w.corner_radius = CornerRadius::same(10);
                w.weak_bg_fill = c.bg;
                w.bg_fill = c.line;
                w.bg_stroke = Stroke::new(1.0_f32, c.line);
            }
            v.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, ACCENT);
        });
    }
}

pub fn set(ctx: &egui::Context, choice: ThemeChoice) {
    let (preference, window) = match choice {
        ThemeChoice::System => (
            egui::ThemePreference::System,
            egui::SystemTheme::SystemDefault,
        ),
        ThemeChoice::Light => (egui::ThemePreference::Light, egui::SystemTheme::Light),
        ThemeChoice::Dark => (egui::ThemePreference::Dark, egui::SystemTheme::Dark),
    };
    ctx.set_theme(preference);
    // Keeps the title bar in step with the content.
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(window));
}

pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(rgb(0x1D0B02)).font(bold(14.0))).fill(ACCENT)
}

pub fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(bold(24.0)));
}

pub fn card(ui: &mut egui::Ui, heading: &str, add: impl FnOnce(&mut egui::Ui)) {
    let c = colors(ui);
    egui::Frame::new()
        .fill(c.surface)
        .stroke(Stroke::new(1.0_f32, c.line))
        .corner_radius(16)
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(620.0));
            ui.label(RichText::new(heading).font(bold(16.0)));
            add(ui);
        });
}

pub fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> bool {
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(40.0, 22.0), egui::Sense::click());
        if response.clicked() {
            *on = !*on;
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, label)
        });
        let t = ui.ctx().animate_bool(response.id, *on);
        let c = colors(ui);
        ui.painter()
            .rect_filled(rect, 11.0, if *on { ACCENT } else { c.line });
        let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
        ui.painter()
            .circle_filled(egui::pos2(x, rect.center().y), 8.0, Color32::WHITE);
        if response.has_focus() {
            let ring = Stroke::new(2.0_f32, c.text);
            ui.painter()
                .rect_stroke(rect, 11.0, ring, egui::StrokeKind::Outside);
        }
        ui.label(label);
        response.clicked()
    })
    .inner
}

/// A little sunrise, colored by name, standing in for a thumbnail.
pub fn art(ui: &egui::Ui, rect: egui::Rect, name: &str) {
    const SKIES: [[u32; 4]; 4] = [
        [0xFF9E6B, 0xFFE08A, 0xE9557A, 0x8A3D7C],
        [0x6FC3FF, 0xFFF1B0, 0x35B8A0, 0x1F6F8B],
        [0x9C8CFF, 0xFFC2A1, 0x6A5AE0, 0x3B2F86],
        [0xFF7F95, 0xFFD36E, 0xFF6A2B, 0xB83A4B],
    ];
    let seed = name
        .bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
    let [sky, sun, far, near] = SKIES[seed % SKIES.len()].map(rgb);
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let (w, h) = (rect.width(), rect.height());
    let at = |x: f32, y: f32| rect.min + egui::vec2(w * x, h * y);
    p.rect_filled(rect, 14.0, sky);
    p.circle_filled(at(0.25 + (seed % 50) as f32 / 100.0, 0.5), h * 0.24, sun);
    p.circle_filled(at(0.15, 1.75), w.max(h) * 0.5, far);
    p.circle_filled(at(0.85, 2.1), w.max(h) * 0.65, near);
    // Paints over whatever pokes past the rounded corners.
    let mask = Stroke::new(6.0_f32, colors(ui).bg);
    ui.painter()
        .rect_stroke(rect, 14.0, mask, egui::StrokeKind::Outside);
}

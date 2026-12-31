//! Window chrome: status bar.
use crate::core::{Command, Status};
use crate::format::{algorithm_label, state_label};
use crate::{theme, PauseAlgorithm};
use eframe::egui::{self, Color32, RichText};

pub fn status_bar(
    ui: &mut egui::Ui,
    status: &Status,
    wallpaper: &str,
    algorithm: PauseAlgorithm,
) -> Option<Command> {
    let mut command = None;
    ui.horizontal(|ui| {
        let (color, host) = match status {
            Status::Playing { .. } => (Color32::from_rgb(92, 190, 112), "Host running"),
            Status::Paused { .. } => (Color32::from_rgb(230, 184, 66), "Host running"),
            Status::Failed { .. } => (Color32::from_rgb(240, 100, 92), "Host error"),
            _ => (Color32::from_gray(150), "Host not running"),
        };
        let state = ui.label(RichText::new(state_label(status)).color(color).strong());
        if let Status::Failed { reason } | Status::Paused { reason } = status {
            state.on_hover_text(reason);
        }
        if let Status::Paused { reason } = status {
            ui.weak(reason);
        }
        ui.separator();
        ui.label(wallpaper);
        ui.separator();
        ui.weak(format!("Auto-pause: {}", algorithm_label(algorithm)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let by_user = matches!(status, Status::Paused { reason } if reason == wallpaper_pause::USER_PAUSE);
            let live = matches!(status, Status::Paused { .. }) || matches!(status, Status::Playing { .. });
            let label = if by_user { "Resume" } else { "Pause" };
            if ui.add_enabled(live, theme::primary(label)).clicked() {
                command = Some(if by_user { Command::ResumeWallpaper } else { Command::PauseWallpaper });
            }
            ui.weak(host);
        });
    });
    command
}

use super::*;
use crate::config::ThemeChoice;
use eframe::egui::{Align2, Color32, RichText};
use wallpaper_pause::USER_PAUSE;

impl SettingsApp {
    pub(super) fn render(&mut self, ctx: &egui::Context) {
        let c = theme::palette(ctx.style().visuals.dark_mode);
        egui::SidePanel::left("navigation")
            .exact_width(212.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(c.surface).inner_margin(16))
            .show(ctx, |ui| self.sidebar(ui));
        if self.config != self.saved || self.rules != self.saved_rules {
            egui::TopBottomPanel::bottom("save")
                .frame(egui::Frame::new().fill(c.surface).inner_margin(14))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("You have unsaved changes.");
                        if ui.add(theme::primary("Save changes")).clicked() {
                            self.save();
                        }
                        if ui.button("Discard").clicked() {
                            self.config = self.saved.clone();
                            self.rules = self.saved_rules.clone();
                        }
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c.bg).inner_margin(22))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| match self.page {
                        Page::Wallpaper => self.library_page(ui),
                        Page::Performance => self.performance(ui),
                        Page::GameMode => self.game_mode(ui),
                        Page::General => self.general(ui),
                        Page::About => self.about(ui),
                    });
            });
    }

    fn logo(&mut self, ui: &mut egui::Ui, size: f32) {
        let texture = self.logo.get_or_insert_with(|| {
            let image = image::load_from_memory(include_bytes!("../../assets/app.png"))
                .map(|image| image.into_rgba8())
                .unwrap_or_default();
            let dims = [image.width() as usize, image.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(dims, image.as_raw());
            ui.ctx()
                .load_texture("logo", pixels, egui::TextureOptions::LINEAR)
        });
        ui.add(egui::Image::new((texture.id(), egui::Vec2::splat(size))));
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            self.logo(ui, 34.0);
            ui.label(RichText::new("RustyWallpaper").font(theme::bold(16.0)));
        });
        ui.add_space(18.0);
        for (page, label) in [
            (Page::Wallpaper, "Library"),
            (Page::Performance, "Performance"),
            (Page::GameMode, "Game Mode"),
            (Page::General, "Settings"),
            (Page::About, "About"),
        ] {
            let item = egui::SelectableLabel::new(self.page == page, label);
            if ui.add_sized([180.0, 38.0], item).clicked() {
                self.page = page;
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let mut choice = self.config.theme;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.spacing_mut().button_padding.x = 8.0;
                for (value, label) in [
                    (ThemeChoice::Light, "Light"),
                    (ThemeChoice::Dark, "Dark"),
                    (ThemeChoice::System, "System"),
                ] {
                    ui.selectable_value(&mut choice, value, label);
                }
            });
            ui.label("Theme");
            if choice != self.config.theme {
                self.config.theme = choice;
                self.saved.theme = choice;
                self.persist();
                theme::set(ui.ctx(), choice);
            }
        });
    }

    fn hero(&mut self, ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 156.0),
            egui::Sense::hover(),
        );
        let file = self.saved.wallpaper.as_ref().and_then(|p| p.file_stem());
        let name = file.map(|n| n.to_string_lossy().into_owned());
        theme::art(ui, rect, name.as_deref().unwrap_or("hello"));
        let detail = match &self.status {
            Status::Playing { .. } => "Playing on your desktop".to_owned(),
            Status::Paused { reason } => format!("Paused: {reason}"),
            Status::Failed { reason } => format!("Couldn’t play: {reason}"),
            _ if name.is_none() => "Choose one below to get started".to_owned(),
            _ => "Not running".to_owned(),
        };
        let panel = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 12.0, rect.bottom() - 74.0),
            rect.max - egui::vec2(12.0, 12.0),
        );
        let p = ui.painter().with_clip_rect(panel.intersect(ui.clip_rect()));
        p.rect_filled(panel, 12.0, Color32::from_black_alpha(165));
        let text = panel.shrink2(egui::vec2(16.0, 9.0));
        let title = name.unwrap_or_else(|| "No wallpaper yet".to_owned());
        p.text(
            text.left_top(),
            Align2::LEFT_TOP,
            title,
            theme::bold(20.0),
            Color32::WHITE,
        );
        p.text(
            text.left_bottom(),
            Align2::LEFT_BOTTOM,
            detail,
            egui::FontId::proportional(13.0),
            Color32::from_gray(225),
        );
        let by_user = matches!(&self.status, Status::Paused { reason } if reason == USER_PAUSE);
        if matches!(self.status, Status::Playing { .. } | Status::Paused { .. }) {
            let button = egui::Rect::from_center_size(
                egui::pos2(panel.right() - 58.0, panel.center().y),
                egui::vec2(92.0, 34.0),
            );
            let label = if by_user { "Resume" } else { "Pause" };
            if ui.put(button, theme::primary(label)).clicked() {
                let _ = self.command_tx.send(if by_user {
                    Command::ResumeWallpaper
                } else {
                    Command::PauseWallpaper
                });
            }
        }
    }

    fn library_page(&mut self, ui: &mut egui::Ui) {
        self.hero(ui);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            theme::title(ui, "Library");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::primary("Add wallpaper")).clicked() {
                    self.show_add = true;
                    self.add_error = None;
                }
                let search = egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search")
                    .desired_width(160.0);
                ui.add(search);
            });
        });
        ui.horizontal(|ui| {
            for (filter, label) in [
                (MediaFilter::All, "All"),
                (MediaFilter::Video, "Video"),
                (MediaFilter::Web, "Web"),
                (MediaFilter::Scene, "Scene"),
                (MediaFilter::Image, "Image"),
            ] {
                ui.selectable_value(&mut self.filter, filter, label);
            }
        });
        let items = self.visible_items();
        if items.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label("Nothing here yet. Add a wallpaper or change the filter.");
            });
            return;
        }
        let columns = ((ui.available_width() / 224.0) as usize).max(1);
        for row in items.chunks(columns) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for item in row {
                    self.library_card(ui, item);
                }
            });
        }
    }

    fn library_card(&mut self, ui: &mut egui::Ui, item: &LibraryItem) {
        let applied = self.saved.wallpaper.as_ref() == Some(&item.path);
        let usable = can_apply(item.media_type);
        ui.vertical(|ui| {
            ui.set_width(210.0);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(210.0, 118.0), egui::Sense::click());
            theme::art(ui, rect, &item.title);
            if applied || response.hovered() || response.has_focus() {
                let ring = egui::Stroke::new(3.0_f32, theme::ACCENT);
                ui.painter()
                    .rect_stroke(rect, 14.0, ring, egui::StrokeKind::Inside);
            }
            if response.clicked() && usable && !applied {
                self.apply(item.path.clone());
            }
            response
                .on_hover_text(if usable {
                    "Click to use. Right-click for more."
                } else {
                    "Web wallpapers aren’t supported yet. Right-click for more."
                })
                .context_menu(|ui| {
                    if ui.button("Copy path").clicked() {
                        ui.ctx().copy_text(item.path.display().to_string());
                        ui.close_menu();
                    }
                    if ui.button("Remove from library").clicked() {
                        self.confirm_remove = Some(item.path.clone());
                        ui.close_menu();
                    }
                });
            ui.add(egui::Label::new(RichText::new(&item.title).font(theme::bold(14.0))).truncate());
            if applied {
                ui.colored_label(theme::ACCENT, "In use");
            } else {
                ui.colored_label(theme::colors(ui).muted, item.media_type.label());
            }
        });
    }

    fn performance(&mut self, ui: &mut egui::Ui) {
        theme::title(ui, "Performance");
        theme::card(ui, "Pause when windows cover the desktop", |ui| {
            for (algorithm, label) in [
                (
                    PauseAlgorithm::Grid,
                    "When windows together cover the screen",
                ),
                (
                    PauseAlgorithm::Foreground,
                    "When the active window fills the screen",
                ),
                (
                    PauseAlgorithm::AllProcess,
                    "When any window fills the screen",
                ),
                (PauseAlgorithm::Off, "Never"),
            ] {
                ui.radio_value(&mut self.config.pause_algorithm, algorithm, label);
            }
        });
        theme::card(ui, "Save power", |ui| {
            let c = &mut self.config;
            theme::switch(ui, &mut c.battery_pause, "Pause on battery");
            theme::switch(
                ui,
                &mut c.battery_saver_pause,
                "Pause when battery saver is on",
            );
            theme::switch(
                ui,
                &mut c.remote_desktop_pause,
                "Pause during remote desktop",
            );
            theme::switch(
                ui,
                &mut c.hardware_acceleration,
                "Use hardware acceleration",
            );
            ui.add(
                egui::Slider::new(&mut c.resume_delay_ms, 0..=3000)
                    .suffix(" ms")
                    .text("Wait before resuming"),
            );
        });
        theme::card(ui, "App rules", |ui| {
            ui.label("Pause while an app is open, or ignore its windows.");
            let mut remove = None;
            for (index, rule) in self.rules.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let name = rule.path.rsplit(['\\', '/']).next().unwrap_or_default();
                    ui.label(name).on_hover_text(&rule.path);
                    ui.selectable_value(&mut rule.rule, AppRuleType::Pause, "Pause");
                    ui.selectable_value(&mut rule.rule, AppRuleType::Ignore, "Ignore");
                    if ui.button("Remove").clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                self.rules.remove(index);
            }
            if ui.button("Add app").clicked() {
                if let Some(path) = pick_exe() {
                    self.rules.push(AppRule {
                        path: path.to_string_lossy().into_owned(),
                        rule: AppRuleType::Pause,
                    });
                }
            }
        });
    }

    fn game_mode(&mut self, ui: &mut egui::Ui) {
        theme::title(ui, "Game Mode");
        theme::card(ui, "Give games the whole machine", |ui| {
            theme::switch(ui, &mut self.config.game_mode, "Pause while gaming");
            ui.add_enabled_ui(self.config.game_mode, |ui| {
                let on = &mut self.config.game_mode_borderless;
                theme::switch(ui, on, "Include borderless fullscreen apps");
            });
        });
        ui.add_enabled_ui(self.config.game_mode, |ui| {
            theme::card(ui, "Your games", |ui| {
                ui.label("These pause the wallpaper while open and not minimized.");
                let mut remove = None;
                for (index, game) in self.config.games.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(game);
                        if ui.button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                }
                if let Some(index) = remove {
                    self.config.games.remove(index);
                }
                if ui.button("Add game").clicked() {
                    let path = pick_exe();
                    if let Some(name) = path.as_ref().and_then(|p| p.file_name()) {
                        let name = name.to_string_lossy().into_owned();
                        if !self.config.games.contains(&name) {
                            self.config.games.push(name);
                        }
                    }
                }
            });
        });
    }

    fn general(&mut self, ui: &mut egui::Ui) {
        theme::title(ui, "Settings");
        theme::card(ui, "Startup", |ui| {
            theme::switch(ui, &mut self.config.start_on_boot, "Start with Windows");
        });
        theme::card(ui, "Troubleshooting", |ui| {
            let mut on = self.config.debug_mode;
            if theme::switch(ui, &mut on, "Debug mode") {
                self.set_debug(on);
            }
            ui.label("Opens a console with live logs from the app and the wallpaper.");
            ui.horizontal(|ui| {
                if self.config.debug_mode && ui.button("Reopen console").clicked() {
                    self.open_console();
                }
                if ui.button("Open config folder").clicked() {
                    if let Some(dir) = self.config_path.parent() {
                        if let Err(error) = std::process::Command::new("explorer").arg(dir).spawn()
                        {
                            tracing::error!(%error, "could not open config folder");
                        }
                    }
                }
            });
        });
    }

    fn about(&mut self, ui: &mut egui::Ui) {
        self.logo(ui, 96.0);
        theme::title(ui, "RustyWallpaper");
        ui.label(concat!("Version ", env!("CARGO_PKG_VERSION")));
        ui.hyperlink_to(
            "Source on GitHub",
            "https://github.com/ayanh7601/RustyEngine",
        );
    }
}

fn pick_exe() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Applications", &["exe"])
        .pick_file()
}

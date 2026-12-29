use crate::config::{AppRule, AppRuleType, AppRules, Config, PauseAlgorithm};
use crate::core::{Command, Status};
use crate::library::{
    add_web_url, import_local, remove_web_url, scan_library, LibraryItem, MediaType,
};
use crate::tray::TrayMenuState;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

pub(crate) enum UiEvent {
    OpenSettings { focus_wallpaper: bool },
    Core(Command),
    Quit,
}

pub(crate) struct SettingsLaunch {
    pub config: Config,
    pub rules: Vec<AppRule>,
    pub config_path: PathBuf,
    pub rules_path: PathBuf,
    pub library_dir: PathBuf,
    pub items: Vec<LibraryItem>,
    pub command_tx: Sender<Command>,
    pub status_rx: Receiver<Status>,
    pub ui_rx: Receiver<UiEvent>,
    pub tray_menu: TrayMenuState,
}

pub(crate) struct SettingsApp {
    config: Config,
    rules: Vec<AppRule>,
    wallpaper_text: String,
    library_dir: PathBuf,
    items: Vec<LibraryItem>,
    selected_path: Option<PathBuf>,
    previewing: Option<PathBuf>,
    search: String,
    filter: MediaFilter,
    page: Page,
    settings_section: SettingsSection,
    display_mode: DisplayMode,
    primary_selected: bool,
    show_add: bool,
    add_url: String,
    create_name: String,
    add_error: Option<String>,
    confirm_remove: Option<PathBuf>,
    status: Status,
    command_tx: Sender<Command>,
    status_rx: Receiver<Status>,
    ui_rx: Receiver<UiEvent>,
    config_path: PathBuf,
    rules_path: PathBuf,
    tray_menu: TrayMenuState,
    focus_wallpaper: bool,
    quitting: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Library,
    DisplaySetup,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsSection {
    General,
    Wallpaper,
    Performance,
    System,
    Screensaver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaFilter {
    All,
    Video,
    Web,
    Scene,
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisplayMode {
    All,
    Choose,
    Span,
}

impl SettingsApp {
    pub(crate) fn new(launch: SettingsLaunch) -> Self {
        let selected_path = launch
            .config
            .wallpaper
            .clone()
            .or_else(|| launch.items.first().map(|item| item.path.clone()));
        let wallpaper_text = launch
            .config
            .wallpaper
            .as_ref()
            .map_or_else(String::new, |path| path.display().to_string());
        Self {
            config: launch.config,
            rules: launch.rules,
            wallpaper_text,
            library_dir: launch.library_dir,
            items: launch.items,
            selected_path,
            previewing: None,
            search: String::new(),
            filter: MediaFilter::All,
            page: Page::Library,
            settings_section: SettingsSection::General,
            display_mode: DisplayMode::All,
            primary_selected: true,
            show_add: false,
            add_url: String::new(),
            create_name: String::new(),
            add_error: None,
            confirm_remove: None,
            status: Status::Stopped,
            command_tx: launch.command_tx,
            status_rx: launch.status_rx,
            ui_rx: launch.ui_rx,
            config_path: launch.config_path,
            rules_path: launch.rules_path,
            tray_menu: launch.tray_menu,
            focus_wallpaper: false,
            quitting: false,
        }
    }

    fn save(&mut self) {
        self.config.wallpaper = if self.wallpaper_text.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(self.wallpaper_text.trim()))
        };
        self.config.pause_smoothing = self.config.pause_smoothing.clamp(0.0, 0.5);
        if let Err(error) = self.config.save_to(&self.config_path) {
            tracing::error!(%error, "could not save config");
        }
        if let Err(error) = AppRules::save_to(&self.rules_path, &self.rules) {
            tracing::error!(%error, "could not save app rules");
        }
        let _ = self
            .command_tx
            .send(Command::UpdateConfig(self.config.clone()));
        let _ = self
            .command_tx
            .send(Command::UpdateAppRules(self.rules.clone()));
    }

    fn apply(&mut self, path: PathBuf) {
        self.config.wallpaper = Some(path.clone());
        self.wallpaper_text = path.display().to_string();
        self.save();
        let _ = self.command_tx.send(Command::StartWallpaper(path));
    }

    fn import_path(&mut self, path: PathBuf) {
        match import_local(&path, &self.library_dir) {
            Ok(imported) => {
                self.items = scan_library(&self.library_dir, self.config.wallpaper.as_deref());
                self.selected_path = Some(imported);
                self.page = Page::Library;
                self.show_add = false;
                self.add_error = None;
            }
            Err(error) => self.add_error = Some(error.to_string()),
        }
    }

    fn add_url(&mut self) {
        let url = self.add_url.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            self.add_error = Some("Enter a URL beginning with http:// or https://".into());
            return;
        }
        let path = PathBuf::from(url);
        if let Err(error) = add_web_url(&self.library_dir, url) {
            self.add_error = Some(format!("Could not save web wallpaper: {error}"));
            return;
        }
        let mut item = LibraryItem::from_path(path.clone());
        item.title = url
            .split('/')
            .next_back()
            .filter(|name| !name.is_empty())
            .unwrap_or("Web wallpaper")
            .to_owned();
        item.media_type = MediaType::Web;
        self.items.retain(|existing| existing.path != path);
        self.items.push(item);
        self.selected_path = Some(path);
        self.page = Page::Library;
        self.show_add = false;
        self.add_error = None;
    }

    fn create_scene(&mut self) {
        let name = self.create_name.trim();
        if name.is_empty() {
            self.add_error = Some("Enter a name for the scene.".into());
            return;
        }
        let safe_name: String = name
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        let dir = self.library_dir.join(&safe_name);
        let result = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(dir.join("manifest.toml"), format!("[scene]\nname = {:?}\ntype = \"shader\"\n\n[params]\nspeed = 1.0\nhue = 210.0\n", name)))
            .and_then(|_| std::fs::write(dir.join("shader.wgsl"), STARTER_SHADER));
        match result {
            Ok(()) => {
                self.items = scan_library(&self.library_dir, self.config.wallpaper.as_deref());
                self.selected_path = Some(dir);
                self.page = Page::Library;
                self.show_add = false;
                self.add_error = None;
            }
            Err(error) => self.add_error = Some(format!("Could not create scene: {error}")),
        }
    }

    fn visible_items(&self) -> Vec<LibraryItem> {
        let query = self.search.to_lowercase();
        self.items
            .iter()
            .filter(|item| {
                let matches_filter = self.filter == MediaFilter::All
                    || matches!(
                        (self.filter, item.media_type),
                        (MediaFilter::Video, MediaType::Video)
                            | (MediaFilter::Web, MediaType::Web)
                            | (MediaFilter::Scene, MediaType::Scene)
                            | (MediaFilter::Image, MediaType::Image)
                    );
                matches_filter
                    && (query.is_empty()
                        || item.title.to_lowercase().contains(&query)
                        || item
                            .path
                            .display()
                            .to_string()
                            .to_lowercase()
                            .contains(&query))
            })
            .cloned()
            .collect()
    }

    fn library_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Library");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("＋ Add wallpaper").clicked() {
                    self.show_add = true;
                    self.add_error = None;
                }
                ui.add_sized(
                    [190.0, 28.0],
                    egui::TextEdit::singleline(&mut self.search).hint_text("Search library"),
                );
            });
        });
        ui.add_space(8.0);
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
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label("Sort: A–Z");
            });
        });
        ui.separator();

        let items = self.visible_items();
        if items.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(48.0);
                ui.heading("Your library is empty");
                ui.label("Import a local wallpaper or create a shader scene to get started.");
                ui.add_space(8.0);
                if ui.button("Add wallpaper").clicked() {
                    self.show_add = true;
                }
            });
            return;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("library_grid")
                .num_columns(3)
                .spacing([12.0, 12.0])
                .show(ui, |ui| {
                    for (index, item) in items.iter().enumerate() {
                        self.library_card(ui, item);
                        if index % 3 == 2 {
                            ui.end_row();
                        }
                    }
                });
        });
    }

    fn library_card(&mut self, ui: &mut egui::Ui, item: &LibraryItem) {
        let selected = self.selected_path.as_ref() == Some(&item.path);
        egui::Frame::group(ui.style())
            .stroke(if selected {
                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(212, 112, 62))
            } else {
                ui.visuals().widgets.noninteractive.bg_stroke
            })
            .show(ui, |ui| {
                ui.set_min_width(178.0);
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(178.0, 96.0), egui::Sense::click());
                let color = media_color(item.media_type);
                ui.painter().rect_filled(rect, 7.0, color);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    item.media_type.label(),
                    egui::FontId::proportional(16.0),
                    egui::Color32::WHITE,
                );
                if response.clicked() {
                    self.selected_path = Some(item.path.clone());
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&item.title).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(item.media_type.label());
                    });
                });
                let applied = self.config.wallpaper.as_ref() == Some(&item.path);
                ui.label(if applied {
                    "Applied · Primary display"
                } else {
                    "Local"
                });
                ui.horizontal(|ui| {
                    if ui.small_button("Preview").clicked() {
                        self.previewing = Some(item.path.clone());
                        self.selected_path = Some(item.path.clone());
                    }
                    if ui
                        .add_enabled(can_apply(item.media_type), egui::Button::new("Apply"))
                        .clicked()
                    {
                        self.selected_path = Some(item.path.clone());
                        self.apply(item.path.clone());
                    }
                    ui.menu_button("More", |ui| {
                        if ui.button("Copy path").clicked() {
                            ui.ctx().copy_text(item.path.display().to_string());
                            ui.close_menu();
                        }
                        if ui.button("Remove from library…").clicked() {
                            self.confirm_remove = Some(item.path.clone());
                            ui.close_menu();
                        }
                    });
                });
            });
    }

    fn details_pane(&mut self, ui: &mut egui::Ui) {
        let Some(path) = self.selected_path.clone() else {
            ui.heading("Details");
            ui.label("Select a wallpaper to see details and display targets.");
            return;
        };
        let Some(item) = self.items.iter().find(|item| item.path == path).cloned() else {
            return;
        };
        ui.heading("Details");
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 142.0),
            egui::Sense::hover(),
        );
        ui.painter()
            .rect_filled(rect, 8.0, media_color(item.media_type));
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if self.previewing.as_ref() == Some(&item.path) {
                "Previewing"
            } else {
                "Live preview"
            },
            egui::FontId::proportional(16.0),
            egui::Color32::WHITE,
        );
        ui.add_space(8.0);
        ui.heading(&item.title);
        ui.label(format!("{} · Local", item.media_type.label()));
        if !can_apply(item.media_type) {
            ui.weak("This item type is not supported by the renderer yet.");
        }
        ui.label(
            egui::RichText::new(item.path.display().to_string())
                .monospace()
                .small(),
        );
        ui.separator();
        ui.heading("Displays");
        ui.radio_value(&mut self.display_mode, DisplayMode::All, "All displays");
        ui.radio_value(
            &mut self.display_mode,
            DisplayMode::Choose,
            "Choose displays",
        );
        ui.radio_value(
            &mut self.display_mode,
            DisplayMode::Span,
            "Span across displays",
        );
        if self.display_mode == DisplayMode::Choose {
            ui.checkbox(
                &mut self.primary_selected,
                "Display 1 · Primary · 1920 × 1080",
            );
        } else {
            ui.label(match self.display_mode {
                DisplayMode::All => "Apply target: all connected displays",
                DisplayMode::Span => "Apply target: span across connected displays",
                DisplayMode::Choose => unreachable!(),
            });
        }
        ui.separator();
        ui.label("Resource estimate: available after engine integration");
        ui.horizontal(|ui| {
            if ui.button("Preview").clicked() {
                self.previewing = Some(item.path.clone());
            }
            if ui
                .add_enabled(can_apply(item.media_type), egui::Button::new("Apply"))
                .clicked()
            {
                self.apply(item.path);
            }
        });
    }

    fn add_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_add {
            return;
        }
        egui::Window::new("Add wallpaper")
            .collapsible(false)
            .resizable(false)
            .default_width(430.0)
            .show(ctx, |ui| {
                ui.label("Choose a local file, add a web URL, or create a shader scene.");
                ui.horizontal(|ui| {
                    if ui.button("Choose file…").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter(
                                "Wallpaper media",
                                &[
                                    "mp4", "m4v", "webm", "mov", "avi", "mkv", "wmv", "gif", "png",
                                    "jpg", "jpeg", "bmp", "webp", "html", "htm",
                                ],
                            )
                            .pick_file()
                        {
                            self.import_path(path);
                        }
                    }
                    if ui.button("Choose scene folder…").clicked() {
                        if let Some(path) = rfd::FileDialog::new().pick_folder() {
                            self.import_path(path);
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [280.0, 26.0],
                        egui::TextEdit::singleline(&mut self.add_url).hint_text("Paste URL"),
                    );
                    if ui.button("Add URL").clicked() {
                        self.add_url();
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [280.0, 26.0],
                        egui::TextEdit::singleline(&mut self.create_name)
                            .hint_text("New scene name"),
                    );
                    if ui.button("Create scene").clicked() {
                        self.create_scene();
                    }
                });
                if let Some(error) = &self.add_error {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
                if ui.button("Close").clicked() {
                    self.show_add = false;
                }
            });
    }

    fn confirm_remove_dialog(&mut self, ctx: &egui::Context) {
        let Some(path) = self.confirm_remove.clone() else {
            return;
        };
        egui::Window::new("Remove wallpaper?")
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Remove {} from the library? The source file will be kept.",
                    path.display()
                ));
                ui.horizontal(|ui| {
                    if ui.button("Remove").clicked() {
                        if item_is_web_url(&path) {
                            if let Err(error) =
                                remove_web_url(&self.library_dir, &path.to_string_lossy())
                            {
                                self.add_error =
                                    Some(format!("Could not remove web wallpaper: {error}"));
                            }
                        }
                        self.items.retain(|item| item.path != path);
                        if self.selected_path.as_ref() == Some(&path) {
                            self.selected_path = None;
                        }
                        self.confirm_remove = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_remove = None;
                    }
                });
            });
    }

    fn display_setup(&mut self, ui: &mut egui::Ui) {
        ui.heading("Display setup");
        ui.label("Choose where the selected wallpaper will be applied.");
        ui.add_space(12.0);
        ui.group(|ui| {
            ui.heading("1 · Primary display");
            ui.label("1920 × 1080 · Connected");
            ui.checkbox(&mut self.primary_selected, "Include this display");
            if let Some(path) = &self.config.wallpaper {
                ui.label(format!("Current wallpaper: {}", path.display()));
            } else {
                ui.label("No wallpaper applied");
            }
        });
        ui.add_space(12.0);
        ui.radio_value(&mut self.display_mode, DisplayMode::All, "All displays");
        ui.radio_value(
            &mut self.display_mode,
            DisplayMode::Choose,
            "Choose displays",
        );
        ui.radio_value(
            &mut self.display_mode,
            DisplayMode::Span,
            "Span across displays",
        );
        ui.label("Display discovery and live arrangement are part of engine integration.");
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Settings");
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                for (section, label) in [
                    (SettingsSection::General, "General"),
                    (SettingsSection::Wallpaper, "Wallpaper"),
                    (SettingsSection::Performance, "Performance"),
                    (SettingsSection::System, "System"),
                    (SettingsSection::Screensaver, "Screensaver"),
                ] {
                    ui.selectable_value(&mut self.settings_section, section, label);
                }
            });
            ui.separator();
            ui.vertical(|ui| match self.settings_section {
                SettingsSection::General => {
                    ui.heading("General");
                    ui.checkbox(&mut self.config.start_on_boot, "Start RustyEngine at login");
                    ui.checkbox(&mut self.config.mute, "Mute wallpaper audio");
                    ui.label("Theme: Dark graphite");
                    ui.label("Library folder: ")
                        .on_hover_text(self.library_dir.display().to_string());
                }
                SettingsSection::Wallpaper => {
                    ui.heading("Wallpaper");
                    ui.label("Active wallpaper");
                    ui.horizontal(|ui| {
                        let response = ui.text_edit_singleline(&mut self.wallpaper_text);
                        if self.focus_wallpaper {
                            response.request_focus();
                            self.focus_wallpaper = false;
                        }
                        if ui.button("Browse…").clicked() {
                            if let Some(path) = rfd::FileDialog::new().pick_file() {
                                self.wallpaper_text = path.display().to_string();
                            }
                        }
                    });
                    ui.label("Apply affects: ")
                        .on_hover_text(display_target_text(
                            self.display_mode,
                            self.primary_selected,
                        ));
                }
                SettingsSection::Performance => self.performance(ui),
                SettingsSection::System => {
                    ui.heading("System");
                    ui.label("Desktop integration is managed by the RustyEngine core.");
                    ui.label("No elevated system changes are needed for this UI slice.");
                }
                SettingsSection::Screensaver => {
                    ui.heading("Screensaver");
                    ui.label("Screensaver support is not part of this slice.");
                }
            });
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Save settings").clicked() {
                self.save();
            }
        });
    }

    fn performance(&mut self, ui: &mut egui::Ui) {
        ui.heading("Pause algorithm");
        for (algorithm, label) in [
            (PauseAlgorithm::Foreground, "Foreground Process"),
            (PauseAlgorithm::AllProcess, "All Process"),
            (PauseAlgorithm::Direct3d, "Direct3D (Game Mode)"),
            (PauseAlgorithm::Grid, "Grid"),
            (PauseAlgorithm::Off, "Off"),
        ] {
            ui.radio_value(&mut self.config.pause_algorithm, algorithm, label);
        }
        let mut smoothing = (self.config.pause_smoothing.clamp(0.0, 0.3) * 100.0).round() as u32;
        if ui
            .add(egui::Slider::new(&mut smoothing, 0..=30).text("Pause smoothing"))
            .changed()
        {
            self.config.pause_smoothing = smoothing as f32 / 100.0;
        }
        ui.label("Pause rules");
        let mut remove = None;
        for (index, rule) in self.rules.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.label(truncate_path(&rule.path));
                if ui
                    .button(match rule.rule {
                        AppRuleType::Pause => "Pause",
                        AppRuleType::Ignore => "Ignore",
                    })
                    .clicked()
                {
                    rule.rule = match rule.rule {
                        AppRuleType::Pause => AppRuleType::Ignore,
                        AppRuleType::Ignore => AppRuleType::Pause,
                    };
                }
                if ui.small_button("Remove").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            self.rules.remove(index);
        }
        if ui.button("+ Add rule").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Applications", &["exe"])
                .pick_file()
            {
                self.rules.push(AppRule {
                    path: path.to_string_lossy().into_owned(),
                    rule: AppRuleType::Pause,
                });
            }
        }
        ui.add(
            egui::DragValue::new(&mut self.config.poll_interval_ms)
                .range(50..=10_000)
                .suffix(" ms")
                .prefix("Poll interval: "),
        );
    }
}

fn item_is_web_url(path: &std::path::Path) -> bool {
    path.to_string_lossy().starts_with("http://") || path.to_string_lossy().starts_with("https://")
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(status) = self.status_rx.try_recv() {
            self.status = status;
            self.tray_menu.update(&self.status);
        }
        while let Ok(event) = self.ui_rx.try_recv() {
            match event {
                UiEvent::OpenSettings { focus_wallpaper } => {
                    self.page = Page::Settings;
                    self.settings_section = if focus_wallpaper {
                        SettingsSection::Wallpaper
                    } else {
                        SettingsSection::General
                    };
                    self.focus_wallpaper = focus_wallpaper;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                UiEvent::Core(command) => {
                    let _ = self.command_tx.send(command);
                }
                UiEvent::Quit => {
                    let _ = self.command_tx.send(Command::Quit);
                    self.quitting = true;
                }
            }
        }
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        egui::SidePanel::left("navigation")
            .exact_width(158.0)
            .show(ctx, |ui| {
                ui.heading("RustyEngine");
                ui.add_space(16.0);
                for (page, label) in [
                    (Page::Library, "Library"),
                    (Page::DisplaySetup, "Display setup"),
                    (Page::Settings, "Settings"),
                ] {
                    if ui.selectable_label(self.page == page, label).clicked() {
                        self.page = page;
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.label("About RustyEngine");
                    ui.label("Help");
                });
            });

        if self.page == Page::Library && ctx.screen_rect().width() >= 900.0 {
            egui::SidePanel::right("details")
                .resizable(true)
                .default_width(282.0)
                .show(ctx, |ui| self.details_pane(ui));
        }
        egui::TopBottomPanel::bottom("status_strip").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(status_text(&self.status));
                ui.separator();
                ui.label("1 display");
                ui.separator();
                ui.label("Core stub · resource use pending");
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| match self.page {
            Page::Library => self.library_page(ui),
            Page::DisplaySetup => self.display_setup(ui),
            Page::Settings => self.settings_page(ui),
        });
        self.add_dialog(ctx);
        self.confirm_remove_dialog(ctx);
        if self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn media_color(media_type: MediaType) -> egui::Color32 {
    match media_type {
        MediaType::Video => egui::Color32::from_rgb(86, 56, 49),
        MediaType::Web => egui::Color32::from_rgb(42, 76, 76),
        MediaType::Scene => egui::Color32::from_rgb(96, 57, 42),
        MediaType::Image => egui::Color32::from_rgb(65, 62, 78),
        MediaType::Unknown => egui::Color32::from_rgb(52, 55, 61),
    }
}

fn can_apply(media_type: MediaType) -> bool {
    matches!(
        media_type,
        MediaType::Scene | MediaType::Video | MediaType::Image
    )
}

fn display_target_text(mode: DisplayMode, primary_selected: bool) -> &'static str {
    match mode {
        DisplayMode::All => "All connected displays",
        DisplayMode::Choose if primary_selected => "Display 1 · Primary",
        DisplayMode::Choose => "No displays selected",
        DisplayMode::Span => "Span across connected displays",
    }
}

fn status_text(status: &Status) -> String {
    match status {
        Status::Stopped => "Stopped".into(),
        Status::Playing { .. } => "Running · playing".into(),
        Status::Paused { reason } => format!("Running · paused ({reason})"),
        Status::GameModeExit => "Stopped · game-mode process exited".into(),
        Status::Failed { reason } => format!("Could not apply · {reason}"),
    }
}

fn truncate_path(path: &str) -> String {
    const MAX: usize = 48;
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= MAX {
        path.to_owned()
    } else {
        format!(
            "…{}",
            chars[chars.len() - (MAX - 1)..].iter().collect::<String>()
        )
    }
}

const STARTER_SHADER: &str = r#"struct Uniforms { time: f32, speed: f32, hue: f32, _pad: f32, };
@group(0) @binding(0) var<uniform> u: Uniforms;
struct VsOut { @builtin(position) pos: vec4<f32>, };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    var out: VsOut; out.pos = vec4(pos[i], 0.0, 1.0); return out;
}
@fragment fn fs() -> @location(0) vec4<f32> {
    let wave = sin(u.time * u.speed + u.hue * 0.01) * 0.08;
    return vec4(0.32 + wave, 0.18 + wave * 0.5, 0.12, 1.0);
}
"#;

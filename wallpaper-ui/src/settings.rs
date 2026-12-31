use crate::config::{AppRule, AppRuleType, AppRules, Config, PauseAlgorithm};
use crate::core::{Command, Status};
use crate::library::{
    add_web_url, import_local, remove_web_url, scan_all_library_items, LibraryItem, MediaType,
};
use crate::theme;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

pub(crate) enum UiEvent {
    OpenLibrary,
    OpenGeneral,
    Status(Status),
}

pub(crate) struct SettingsLaunch {
    pub config: Config,
    pub rules: Vec<AppRule>,
    pub config_path: PathBuf,
    pub rules_path: PathBuf,
    pub library_dir: PathBuf,
    pub scene_dir: PathBuf,
    pub items: Vec<LibraryItem>,
    pub show_settings: bool,
    pub command_tx: Sender<Command>,
    pub ui_rx: Receiver<UiEvent>,
    pub visibility: Arc<AtomicBool>,
}

pub(crate) struct SettingsApp {
    config: Config,
    rules: Vec<AppRule>,
    wallpaper_text: String,
    library_dir: PathBuf,
    scene_dir: PathBuf,
    items: Vec<LibraryItem>,
    selected_path: Option<PathBuf>,
    search: String,
    filter: MediaFilter,
    page: Page,
    toast: Option<(&'static str, std::time::Instant)>,
    show_add: bool,
    add_url: String,
    create_name: String,
    add_error: Option<String>,
    confirm_remove: Option<PathBuf>,
    status: Status,
    command_tx: Sender<Command>,
    ui_rx: Receiver<UiEvent>,
    config_path: PathBuf,
    rules_path: PathBuf,
    visible: bool,
    first_frame: bool,
    visibility: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Wallpaper,
    Performance,
    GameMode,
    General,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaFilter {
    All,
    Video,
    Web,
    Scene,
    Image,
}

impl SettingsApp {
    pub(crate) fn new(launch: SettingsLaunch) -> Self {
        launch
            .visibility
            .store(launch.show_settings, Ordering::Relaxed);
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
            scene_dir: launch.scene_dir,
            items: launch.items,
            selected_path,
            search: String::new(),
            filter: MediaFilter::All,
            page: if launch.show_settings {
                Page::General
            } else {
                Page::Wallpaper
            },
            toast: None,
            show_add: false,
            add_url: String::new(),
            create_name: String::new(),
            add_error: None,
            confirm_remove: None,
            status: Status::Stopped,
            command_tx: launch.command_tx,
            ui_rx: launch.ui_rx,
            config_path: launch.config_path,
            rules_path: launch.rules_path,
            visible: launch.show_settings,
            first_frame: true,
            visibility: launch.visibility,
        }
    }

    fn save(&mut self) {
        self.config.wallpaper = if self.wallpaper_text.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(self.wallpaper_text.trim()))
        };
        let mut message = "Settings saved";
        if let Err(error) = self.config.save_to(&self.config_path) {
            message = "Could not save settings";
            tracing::error!(%error, "could not save config");
        }
        if let Err(error) = AppRules::save_to(&self.rules_path, &self.rules) {
            message = "Could not save app rules";
            tracing::error!(%error, "could not save app rules");
        }
        self.toast = Some((message, std::time::Instant::now()));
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
        let destination = if path.is_dir() {
            &self.scene_dir
        } else {
            &self.library_dir
        };
        match import_local(&path, destination) {
            Ok(imported) => {
                self.items = scan_all_library_items(self.config.wallpaper.as_deref());
                self.selected_path = Some(imported);
                self.page = Page::Wallpaper;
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
        self.page = Page::Wallpaper;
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
        let dir = self.scene_dir.join(&safe_name);
        let result = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(dir.join("manifest.toml"), format!("[scene]\nname = {:?}\ntype = \"shader\"\n\n[params]\nspeed = 1.0\nhue = 210.0\n", name)))
            .and_then(|_| std::fs::write(dir.join("shader.wgsl"), STARTER_SHADER));
        match result {
            Ok(()) => {
                self.items = scan_all_library_items(self.config.wallpaper.as_deref());
                self.selected_path = Some(dir);
                self.page = Page::Wallpaper;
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
            theme::title(ui, "Wallpaper");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::primary("Add wallpaper")).clicked() {
                    self.show_add = true;
                    self.add_error = None;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search library")
                        .desired_width(200.0),
                );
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
        ui.add_space(8.0);

        let items = self.visible_items();
        if items.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(72.0);
                if self.items.is_empty() {
                    ui.heading("Your library is empty");
                    ui.label("Add a video, image or shader scene to get started.");
                } else {
                    ui.heading("No matching wallpapers");
                    if ui.button("Clear search and filter").clicked() {
                        self.search.clear();
                        self.filter = MediaFilter::All;
                    }
                }
            });
            return;
        }

        let columns = ((ui.available_width() / 232.0) as usize).max(1);
        egui::ScrollArea::vertical().show(ui, |ui| {
            for row in items.chunks(columns) {
                ui.horizontal_top(|ui| {
                    for item in row {
                        self.library_card(ui, item);
                    }
                });
            }
        });
    }

    fn library_card(&mut self, ui: &mut egui::Ui, item: &LibraryItem) {
        let selected = self.selected_path.as_ref() == Some(&item.path);
        let applied = self.config.wallpaper.as_ref() == Some(&item.path);
        ui.vertical(|ui| {
            ui.set_width(220.0);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(220.0, 124.0), egui::Sense::click());
            theme::art(
                ui,
                rect,
                media_color(item.media_type),
                item.media_type.label(),
            );
            if selected || response.hovered() || response.has_focus() {
                let color = if selected { theme::ACCENT } else { theme::LINE };
                ui.painter().rect_stroke(
                    rect,
                    8.0,
                    egui::Stroke::new(2.0_f32, color),
                    egui::StrokeKind::Outside,
                );
            }
            if response.clicked() {
                self.selected_path = Some(item.path.clone());
            }
            if response.double_clicked() && can_apply(item.media_type) {
                self.apply(item.path.clone());
            }
            response.context_menu(|ui| {
                if ui.button("Copy path").clicked() {
                    ui.ctx().copy_text(item.path.display().to_string());
                    ui.close_menu();
                }
                if ui.button("Remove from library").clicked() {
                    self.confirm_remove = Some(item.path.clone());
                    ui.close_menu();
                }
            });
            ui.add(egui::Label::new(egui::RichText::new(&item.title).strong()).truncate());
            if applied {
                ui.colored_label(theme::ACCENT, "Applied");
            } else {
                ui.weak(item.media_type.label());
            }
        });
    }

    fn details_pane(&mut self, ui: &mut egui::Ui) {
        let selected = self
            .items
            .iter()
            .find(|item| Some(&item.path) == self.selected_path.as_ref())
            .cloned();
        let Some(item) = selected else {
            ui.weak("Select a wallpaper to see its details.");
            return;
        };
        let size = egui::vec2(ui.available_width(), 150.0);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        theme::art(
            ui,
            rect,
            media_color(item.media_type),
            item.media_type.label(),
        );
        ui.heading(&item.title);
        ui.add(
            egui::Label::new(
                egui::RichText::new(item.path.display().to_string())
                    .small()
                    .weak(),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        if !can_apply(item.media_type) {
            ui.weak("This type can't be applied yet.");
        }
        if ui
            .add_enabled(
                can_apply(item.media_type),
                theme::primary("Apply wallpaper"),
            )
            .clicked()
        {
            self.apply(item.path.clone());
        }
        if ui.button("Remove from library").clicked() {
            self.confirm_remove = Some(item.path);
        }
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
                if let Some(error) = &self.add_error {
                    ui.label(error);
                }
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
                        if self.config.wallpaper.as_ref() == Some(&path) {
                            self.wallpaper_text.clear();
                            self.save();
                            let _ = self.command_tx.send(Command::StopWallpaper);
                        }
                        // Delete the library's own copy, or the next rescan lists it again.
                        if path.parent() == Some(self.library_dir.as_path()) {
                            if let Err(error) = remove_library_file(&path) {
                                self.add_error = Some(format!("Could not delete file: {error}"));
                                return;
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

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        match self.page {
            Page::Performance => {
                theme::title(ui, "Performance");
                self.performance(ui);
            }
            Page::GameMode => {
                theme::title(ui, "Game Mode");
                self.game_mode(ui);
            }
            Page::General => {
                theme::title(ui, "General");
                ui.checkbox(&mut self.config.start_on_boot, "Start at login");
                ui.weak(
                    "Saved to config. Check that Windows startup registration works on your build.",
                );
                ui.checkbox(&mut self.config.mute, "Mute wallpaper audio");
                ui.weak("Audio support is coming soon.");
                ui.add_space(12.0);
                ui.label("Config file");
                ui.weak(self.config_path.display().to_string());
                if ui.button("Open config folder").clicked() {
                    if let Some(dir) = self.config_path.parent() {
                        if let Err(error) = std::process::Command::new("explorer").arg(dir).spawn()
                        {
                            tracing::error!(%error, "could not open config folder");
                        }
                    }
                }
            }
            _ => {
                theme::title(ui, "About");
                ui.label(concat!("RustyWallpaper ", env!("CARGO_PKG_VERSION")));
                ui.hyperlink_to(
                    "Source on GitHub",
                    "https://github.com/ayanh7601/RustyEngine",
                );
                return;
            }
        }
        ui.add_space(16.0);
        if ui.add(theme::primary("Save settings")).clicked() {
            self.save();
        }
    }

    fn game_mode(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.config.game_mode, "Pause wallpaper while gaming");
        ui.weak("Works alongside your Performance settings.");
        ui.add_space(12.0);
        ui.add_enabled_ui(self.config.game_mode, |ui| {
            ui.checkbox(
                &mut self.config.game_mode_borderless,
                "Also detect borderless fullscreen",
            );
            ui.weak("Any app in front that fills a screen counts, including fullscreen video.");
            ui.add_space(12.0);
            ui.heading("Always treat as games");
            ui.weak("Pauses while one of these has a window that is not minimized.");
            let mut remove = None;
            for (index, game) in self.config.games.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(game);
                    if ui.small_button("Remove").clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                self.config.games.remove(index);
            }
            if ui.button("+ Add game").clicked() {
                let picked = rfd::FileDialog::new()
                    .add_filter("Applications", &["exe"])
                    .pick_file();
                if let Some(name) = picked.as_ref().and_then(|path| path.file_name()) {
                    let name = name.to_string_lossy().into_owned();
                    if !self.config.games.contains(&name) {
                        self.config.games.push(name);
                    }
                }
            }
        });
    }

    fn performance(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(
            &mut self.config.hardware_acceleration,
            "Use hardware acceleration when available",
        );
        ui.add_space(12.0);
        ui.heading("Pause when windows cover the desktop");
        for (algorithm, label) in [
            (
                PauseAlgorithm::Grid,
                "Grid: windows cover 95% of the screen",
            ),
            (
                PauseAlgorithm::Foreground,
                "Foreground: the active window fills the screen",
            ),
            (
                PauseAlgorithm::AllProcess,
                "All windows: any window fills the screen",
            ),
            (PauseAlgorithm::Off, "Off"),
        ] {
            ui.radio_value(&mut self.config.pause_algorithm, algorithm, label);
        }
        ui.add_space(12.0);
        ui.heading("Also pause");
        ui.checkbox(&mut self.config.battery_pause, "On battery power");
        ui.checkbox(
            &mut self.config.battery_saver_pause,
            "When battery saver is on",
        );
        ui.checkbox(
            &mut self.config.remote_desktop_pause,
            "During remote desktop",
        );
        ui.add(
            egui::Slider::new(&mut self.config.resume_delay_ms, 0..=3000).text("Resume delay (ms)"),
        );
        ui.add(
            egui::DragValue::new(&mut self.config.poll_interval_ms)
                .range(50..=10_000)
                .suffix(" ms")
                .prefix("Check every "),
        );
        ui.add_space(12.0);
        ui.heading("App rules");
        ui.weak("Pause: while the app is open. Ignore: its windows never pause the wallpaper.");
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
    }
}

/// The host may hold the file for a moment after being told to stop.
fn remove_library_file(path: &std::path::Path) -> std::io::Result<()> {
    let mut attempts = 0;
    loop {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) if attempts < 20 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

fn item_is_web_url(path: &std::path::Path) -> bool {
    path.to_string_lossy().starts_with("http://") || path.to_string_lossy().starts_with("https://")
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.ui_rx.try_recv() {
            match event {
                UiEvent::OpenLibrary => {
                    self.page = Page::Wallpaper;
                    self.visible = true;
                    self.visibility.store(true, Ordering::Relaxed);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
                UiEvent::OpenGeneral => {
                    self.page = Page::General;
                    self.visible = true;
                    self.visibility.store(true, Ordering::Relaxed);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
                UiEvent::Status(status) => {
                    self.status = status;
                    if self.visibility.load(Ordering::Relaxed) {
                        self.visible = true;
                    }
                }
            }
        }
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.visible = false;
            self.visibility.store(false, Ordering::Relaxed);
        }

        // eframe shows the window after the first frame even if it was created
        // with `with_visible(false)`. Viewport commands run after that, so this
        // hides it again when the app is meant to start in the tray.
        if std::mem::take(&mut self.first_frame) && !self.visibility.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        // The tray can make the window visible before its Open event is handled.
        // Keep the paint gate aligned with that shared state so a wake cannot
        // leave the window showing an unpainted frame.
        if self.visibility.load(Ordering::Relaxed) {
            self.visible = true;
        }

        if !self.visible {
            if self
                .toast
                .is_some_and(|(_, since)| since.elapsed() >= std::time::Duration::from_secs(3))
            {
                self.toast = None;
            }
            return;
        }

        let name = self.config.wallpaper.as_ref().and_then(|p| p.file_name());
        let name = name.map_or_else(
            || "No wallpaper".into(),
            |n| n.to_string_lossy().into_owned(),
        );
        egui::TopBottomPanel::bottom("status_bar")
            .frame(theme::side(theme::PANEL))
            .show(ctx, |ui| {
                let algorithm = self.config.pause_algorithm;
                if let Some(command) = crate::ui::status_bar(ui, &self.status, &name, algorithm) {
                    let _ = self.command_tx.send(command);
                }
            });
        egui::SidePanel::left("navigation")
            .exact_width(176.0)
            .resizable(false)
            .frame(theme::side(theme::PANEL))
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("RustyWallpaper").size(18.0).strong());
                ui.add_space(16.0);
                for (page, label) in [
                    (Page::Wallpaper, "Wallpaper"),
                    (Page::Performance, "Performance"),
                    (Page::GameMode, "Game Mode"),
                    (Page::General, "General"),
                    (Page::About, "About"),
                ] {
                    let item = egui::SelectableLabel::new(self.page == page, label);
                    if ui.add_sized([ui.available_width(), 34.0], item).clicked() {
                        self.page = page;
                    }
                }
            });
        if self.page == Page::Wallpaper && ctx.screen_rect().width() >= 900.0 {
            egui::SidePanel::right("details")
                .resizable(true)
                .default_width(282.0)
                .frame(theme::side(theme::PANEL))
                .show(ctx, |ui| self.details_pane(ui));
        }
        egui::CentralPanel::default()
            .frame(theme::side(theme::BG))
            .show(ctx, |ui| match self.page {
                Page::Wallpaper => self.library_page(ui),
                _ => {
                    egui::ScrollArea::vertical().show(ui, |ui| self.settings_page(ui));
                }
            });
        self.add_dialog(ctx);
        self.confirm_remove_dialog(ctx);
        if let Some((message, since)) = self.toast {
            let remaining = std::time::Duration::from_secs(3).saturating_sub(since.elapsed());
            if remaining.is_zero() {
                self.toast = None;
            } else {
                egui::Area::new("toast".into())
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -80.0])
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(message));
                    });
                ctx.request_repaint_after(remaining);
            }
        }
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

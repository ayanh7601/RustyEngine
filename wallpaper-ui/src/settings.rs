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

mod views;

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
    saved: Config,
    saved_rules: Vec<AppRule>,
    console: Option<std::process::Child>,
    logo: Option<egui::TextureHandle>,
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
        let mut app = Self {
            saved: launch.config.clone(),
            saved_rules: launch.rules.clone(),
            console: None,
            logo: None,
            config: launch.config,
            rules: launch.rules,
            wallpaper_text,
            library_dir: launch.library_dir,
            scene_dir: launch.scene_dir,
            items: launch.items,
            selected_path,
            search: String::new(),
            filter: MediaFilter::All,
            page: Page::Wallpaper,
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
        };
        if app.config.debug_mode {
            app.open_console();
        }
        app
    }

    fn open_console(&mut self) {
        self.close_console();
        match crate::console::spawn(&crate::runtime::host_log(&self.config_path)) {
            Ok(child) => self.console = Some(child),
            Err(error) => tracing::error!(%error, "could not open the debug console"),
        }
    }

    fn close_console(&mut self) {
        if let Some(mut child) = self.console.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Takes effect at once, without saving other pending edits.
    fn set_debug(&mut self, on: bool) {
        self.config.debug_mode = on;
        self.saved.debug_mode = on;
        self.persist();
        if on {
            self.open_console();
        } else {
            self.close_console();
        }
        // Restarts the wallpaper so it picks up the log level.
        let _ = self
            .command_tx
            .send(Command::UpdateConfig(self.saved.clone()));
    }

    fn persist(&mut self) {
        if let Err(error) = self.saved.save_to(&self.config_path) {
            tracing::error!(%error, "could not save config");
        }
    }

    fn save(&mut self) {
        self.config.wallpaper = if self.wallpaper_text.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(self.wallpaper_text.trim()))
        };
        let mut message = "Settings saved";
        if self.config.start_on_boot != self.saved.start_on_boot {
            if let Err(error) = set_start_with_windows(self.config.start_on_boot) {
                message = "Could not change startup setting";
                tracing::error!(%error, "could not change startup setting");
                self.config.start_on_boot = self.saved.start_on_boot;
            }
        }
        if let Err(error) = self.config.save_to(&self.config_path) {
            message = "Could not save settings";
            tracing::error!(%error, "could not save config");
        }
        if let Err(error) = AppRules::save_to(&self.rules_path, &self.rules) {
            message = "Could not save app rules";
            tracing::error!(%error, "could not save app rules");
        }
        self.saved = self.config.clone();
        self.saved_rules = self.rules.clone();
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
                    ui.colored_label(egui::Color32::from_rgb(220, 70, 60), error);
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
        if self.first_frame {
            theme::set(ctx, self.config.theme);
        }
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
                    if status != self.status {
                        tracing::info!("status: {status:?}");
                    }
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

        self.render(ctx);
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

/// Adds or removes the per-user "Run" entry.
fn set_start_with_windows(on: bool) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut command = std::process::Command::new("reg");
    command.creation_flags(0x0800_0000); // no console flash
    if on {
        let run = format!("\"{}\" --start-hidden", std::env::current_exe()?.display());
        command.args(["add", KEY, "/v", "RustyWallpaper", "/d", &run, "/f"]);
    } else {
        command.args(["delete", KEY, "/v", "RustyWallpaper", "/f"]);
    }
    // Deleting an entry that is not there also "fails".
    if !command.status()?.success() && on {
        return Err(std::io::Error::other("reg.exe failed"));
    }
    Ok(())
}

fn can_apply(media_type: MediaType) -> bool {
    matches!(
        media_type,
        MediaType::Scene | MediaType::Video | MediaType::Image
    )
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

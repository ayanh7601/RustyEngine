use crate::config::{AppRules, Config};
use crate::core::{Command, Status};
use crate::library::scan_all_library_items;
use crate::runtime::WallpaperCore;
use crate::settings::{SettingsApp, SettingsLaunch, UiEvent};
use crate::LaunchOptions;
use anyhow::{Context, Result};
use eframe::egui;
use muda::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use std::collections::HashMap;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use tray_icon::menu::MenuEvent;
use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};

const STATUS_ID: &str = "status";
const PAUSE_ID: &str = "pause";
const RESUME_ID: &str = "resume";
const SETTINGS_ID: &str = "settings";
const WALLPAPER_ID: &str = "wallpaper";
const QUIT_ID: &str = "quit";

#[derive(Clone)]
pub(crate) struct TrayMenuState {
    status: MenuItem,
    pause: MenuItem,
    resume: MenuItem,
}

impl TrayMenuState {
    pub(crate) fn update(&self, status: &Status) {
        let (text, can_pause, can_resume) = match status {
            Status::Stopped => ("Status: Stopped".to_owned(), false, false),
            Status::Playing { scene } => {
                let name = scene
                    .file_name()
                    .unwrap_or(scene.as_os_str())
                    .to_string_lossy();
                (format!("Status: Playing — {name}"), true, false)
            }
            Status::Paused { .. } => ("Status: Paused".to_owned(), false, true),
            Status::GameModeExit => ("Status: Stopped".to_owned(), false, false),
            Status::Failed { reason } => (format!("Status: Failed — {reason}"), false, false),
        };
        self.status.set_text(&text);
        self.pause.set_enabled(can_pause);
        self.resume.set_enabled(can_resume);
    }
}

pub(crate) fn run(options: LaunchOptions) -> Result<()> {
    let default_config_path = Config::path().context("cannot determine config directory")?;
    let config_path = options.config_path.unwrap_or(default_config_path);
    let first_launch = !config_path.exists();
    let mut config = Config::load_from(&config_path);
    let rules_path = AppRules::path_for_config(&config_path);
    let mut rules = AppRules::load_from(&rules_path);
    let data_dir = config_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let library_dir = data_dir.join("wallpapers");
    let scene_dir = data_dir.join("scenes");
    std::fs::create_dir_all(&library_dir)?;
    std::fs::create_dir_all(&scene_dir)?;
    if first_launch {
        config.save_to(&config_path)?;
        AppRules::save_to(&rules_path, &rules)?;
    } else if !rules_path.exists() {
        AppRules::save_to(&rules_path, &rules)?;
    }
    config.pause_smoothing = config.pause_smoothing.clamp(0.0, 0.5);
    let items = scan_all_library_items(config.wallpaper.as_deref());

    let (command_tx, command_rx) = channel();
    let (status_tx, status_rx) = channel();
    let core = WallpaperCore::spawn(
        command_rx,
        status_tx,
        config_path.clone(),
        AppRules::path_for_config(&config_path),
    );
    // Shared with the tray's Quit item, which cannot rely on the UI loop: a
    // hidden window may not be redrawn.
    let core = Arc::new(Mutex::new(Some(core)));
    command_tx.send(Command::UpdateConfig(config.clone()))?;
    command_tx.send(Command::UpdateAppRules(rules.clone()))?;
    if let Some(wallpaper) = config.wallpaper.clone() {
        command_tx.send(Command::StartWallpaper(wallpaper))?;
    }

    let (ui_tx, ui_rx) = channel();
    let status_item = MenuItem::with_id(STATUS_ID, "Status: Stopped", false, None);
    let pause_item = MenuItem::with_id(PAUSE_ID, "Pause", false, None);
    let resume_item = MenuItem::with_id(RESUME_ID, "Resume", false, None);
    let settings_item = MenuItem::with_id(SETTINGS_ID, "Settings…", true, None);
    let library_item = MenuItem::with_id(WALLPAPER_ID, "Wallpaper Library…", true, None);
    let change_menu = Submenu::new("Change Wallpaper", true);
    let mut wallpaper_actions = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        let id = format!("wallpaper-{index}");
        let entry = MenuItem::with_id(id.clone(), item.title.clone(), true, None);
        change_menu.append(&entry)?;
        wallpaper_actions.insert(id, item.path.clone());
    }
    if wallpaper_actions.is_empty() {
        change_menu.append(&MenuItem::new("No wallpapers found", false, None))?;
    }
    let quit_item = MenuItem::with_id(QUIT_ID, "Quit", true, None);
    let menu = Menu::new();
    menu.append(&status_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&pause_item)?;
    menu.append(&resume_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&library_item)?;
    menu.append(&change_menu)?;
    menu.append(&settings_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&quit_item)?;
    let tray_menu = TrayMenuState {
        status: status_item,
        pause: pause_item,
        resume: resume_item,
    };

    let icon_bytes = image::load_from_memory(include_bytes!("../assets/tray.png"))?.into_rgba8();
    let icon = Icon::from_rgba(icon_bytes.into_raw(), 32, 32)?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("RustyWallpaper")
        .with_menu(Box::new(menu))
        .with_icon(icon)
        .build()?;

    let event_tx = ui_tx.clone();
    let actions = wallpaper_actions;
    let quit_tx = command_tx.clone();
    let quit_core = Arc::clone(&core);
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let id = event.id.0;
        let event = match id.as_str() {
            PAUSE_ID => UiEvent::Core(Command::PauseWallpaper),
            RESUME_ID => UiEvent::Core(Command::ResumeWallpaper),
            SETTINGS_ID => UiEvent::OpenGeneral,
            WALLPAPER_ID => UiEvent::OpenLibrary,
            QUIT_ID => {
                // Wait for the core to stop the wallpaper host before exiting.
                let _ = quit_tx.send(Command::Quit);
                if let Some(core) = quit_core.lock().ok().and_then(|mut core| core.take()) {
                    let _ = core.join();
                }
                std::process::exit(0);
            }
            _ => match actions.get(&id) {
                Some(path) => UiEvent::Core(Command::StartWallpaper(path.clone())),
                None => return,
            },
        };
        let _ = event_tx.send(event);
    }));

    let event_tx = ui_tx.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        use tray_icon::{MouseButton, TrayIconEvent};
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                ..
            } | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            }
        ) {
            let _ = event_tx.send(UiEvent::OpenGeneral);
        }
    }));

    let visible = options.show_settings;
    let app = SettingsApp::new(SettingsLaunch {
        config,
        rules: std::mem::take(&mut rules),
        config_path: config_path.clone(),
        rules_path,
        library_dir,
        scene_dir,
        items,
        show_settings: options.show_settings,
        command_tx: command_tx.clone(),
        status_rx,
        ui_rx,
        tray_menu,
    });
    let app_icon = image::load_from_memory(include_bytes!("../assets/app.png"))?.into_rgba8();
    let app_icon = egui::IconData {
        rgba: app_icon.into_raw(),
        width: 128,
        height: 128,
    };
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RustyWallpaper")
            .with_icon(app_icon)
            .with_inner_size([800.0, 600.0])
            .with_min_inner_size([720.0, 480.0])
            .with_visible(visible),
        ..Default::default()
    };
    let result = eframe::run_native(
        "RustyWallpaper",
        native_options,
        Box::new(move |creation_context| {
            crate::theme::apply(&creation_context.egui_ctx);
            Ok(Box::new(app))
        }),
    );
    let _ = command_tx.send(Command::Quit);
    if let Some(core) = core.lock().ok().and_then(|mut core| core.take()) {
        core.join()
            .map_err(|_| anyhow::anyhow!("wallpaper core thread panicked"))?;
    }
    drop(tray);
    result.map_err(|error| anyhow::anyhow!("running RustyWallpaper settings window: {error:?}"))
}

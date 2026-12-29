use crate::config::{AppRules, Config};
use crate::core::{Command, Status};
use crate::library::scan_library;
use crate::runtime::WallpaperCore;
use crate::settings::{SettingsApp, SettingsLaunch, UiEvent};
use crate::LaunchOptions;
use anyhow::{Context, Result};
use eframe::egui;
use muda::{Menu, MenuItem, PredefinedMenuItem};
use std::sync::mpsc::channel;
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
            Status::Stopped => ("Status: Stopped", false, false),
            Status::Playing { .. } => ("Status: Playing", true, false),
            Status::Paused { .. } => ("Status: Paused", false, true),
            Status::GameModeExit => ("Status: Stopped", false, false),
            Status::Failed { .. } => ("Status: Error", false, false),
        };
        self.status.set_text(text);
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
    let library_dir = config_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("library");
    if first_launch {
        config.save_to(&config_path)?;
        AppRules::save_to(&rules_path, &rules)?;
    } else if !rules_path.exists() {
        AppRules::save_to(&rules_path, &rules)?;
    }
    config.pause_smoothing = config.pause_smoothing.clamp(0.0, 0.5);
    let items = scan_library(&library_dir, config.wallpaper.as_deref());

    let (command_tx, command_rx) = channel();
    let (status_tx, status_rx) = channel();
    let core = WallpaperCore::spawn(command_rx, status_tx);
    command_tx.send(Command::UpdateAppRules(rules.clone()))?;
    if let Some(wallpaper) = config.wallpaper.clone() {
        command_tx.send(Command::StartWallpaper(wallpaper))?;
    }

    let (ui_tx, ui_rx) = channel();
    let status_item = MenuItem::with_id(STATUS_ID, "Status: Stopped", false, None);
    let pause_item = MenuItem::with_id(PAUSE_ID, "Pause", false, None);
    let resume_item = MenuItem::with_id(RESUME_ID, "Resume", false, None);
    let settings_item = MenuItem::with_id(SETTINGS_ID, "Settings…", true, None);
    let wallpaper_item = MenuItem::with_id(WALLPAPER_ID, "Change Wallpaper…", true, None);
    let quit_item = MenuItem::with_id(QUIT_ID, "Quit", true, None);
    let menu = Menu::new();
    menu.append(&status_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&pause_item)?;
    menu.append(&resume_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&settings_item)?;
    menu.append(&wallpaper_item)?;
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
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let event = match event.id.0.as_str() {
            PAUSE_ID => UiEvent::Core(Command::PauseWallpaper),
            RESUME_ID => UiEvent::Core(Command::ResumeWallpaper),
            SETTINGS_ID => UiEvent::OpenSettings {
                focus_wallpaper: false,
            },
            WALLPAPER_ID => UiEvent::OpenSettings {
                focus_wallpaper: true,
            },
            QUIT_ID => UiEvent::Quit,
            _ => return,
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
            let _ = event_tx.send(UiEvent::OpenSettings {
                focus_wallpaper: false,
            });
        }
    }));

    let visible = options.show_settings || (!options.start_hidden && first_launch);
    let app = SettingsApp::new(SettingsLaunch {
        config,
        rules: std::mem::take(&mut rules),
        config_path: config_path.clone(),
        rules_path,
        library_dir,
        items,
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
            .with_title("RustyEngine")
            .with_icon(app_icon)
            .with_visible(visible),
        ..Default::default()
    };
    let result = eframe::run_native(
        "RustyEngine",
        native_options,
        Box::new(move |creation_context| {
            creation_context.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(app))
        }),
    );
    let _ = command_tx.send(Command::Quit);
    core.join()
        .map_err(|_| anyhow::anyhow!("wallpaper core thread panicked"))?;
    drop(tray);
    result.map_err(|error| anyhow::anyhow!("running RustyWallpaper settings window: {error:?}"))
}

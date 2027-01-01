use crate::config::{AppRules, Config};
use crate::core::{Command, Status};
use crate::library::scan_all_library_items;
use crate::runtime::WallpaperCore;
use crate::settings::{SettingsApp, SettingsLaunch, UiEvent};
use crate::LaunchOptions;
use anyhow::{anyhow, Context, Result};
use eframe::egui;
use muda::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use tray_icon::menu::MenuEvent;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging as wm;

const STATUS_ID: &str = "status";
const PAUSE_ID: &str = "pause";
const RESUME_ID: &str = "resume";
const SETTINGS_ID: &str = "settings";
const WALLPAPER_ID: &str = "wallpaper";
const QUIT_ID: &str = "quit";
const WM_APP_STATUS: u32 = wm::WM_APP + 10;

pub(crate) struct TrayMenuState {
    status: MenuItem,
    pause: MenuItem,
    resume: MenuItem,
}

impl TrayMenuState {
    fn update(&self, status: &Status) {
        let (text, can_pause, can_resume) = match status {
            Status::Stopped => ("Status: Stopped".to_owned(), false, false),
            Status::Playing { scene } => {
                let name = scene
                    .file_name()
                    .unwrap_or(scene.as_os_str())
                    .to_string_lossy();
                (format!("Status: Playing — {name}"), true, false)
            }
            Status::Paused { reason } => {
                let by_user = reason == wallpaper_pause::USER_PAUSE;
                (format!("Status: Paused ({reason})"), !by_user, by_user)
            }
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
    let show_settings = options.show_settings || (first_launch && !options.start_hidden);
    let config = Config::load_from(&config_path);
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
    let visibility = Arc::new(AtomicBool::new(show_settings));
    let repaint_context = Arc::new(Mutex::new(None));
    let latest_status = Arc::new(Mutex::new(Status::Stopped));
    let window_handle = Arc::new(AtomicIsize::new(0));
    let menu_entries = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            (
                format!("wallpaper-{index}"),
                item.title.clone(),
                item.path.clone(),
            )
        })
        .collect();
    let (tray_ready_tx, tray_ready_rx) = sync_channel(1);
    let tray_visibility = Arc::clone(&visibility);
    let tray_context = Arc::clone(&repaint_context);
    let tray_latest_status = Arc::clone(&latest_status);
    let tray_core = Arc::clone(&core);
    let tray_window = Arc::clone(&window_handle);
    let tray_commands = command_tx.clone();
    let tray_thread = thread::Builder::new()
        .name("rusty-wallpaper-tray".into())
        .spawn(move || {
            tray_message_loop(
                menu_entries,
                status_rx,
                ui_tx,
                tray_commands,
                tray_core,
                tray_visibility,
                tray_context,
                tray_latest_status,
                tray_window,
                tray_ready_tx,
            )
        })?;
    let tray_thread_id = match tray_ready_rx.recv() {
        Ok(Ok(thread_id)) => thread_id,
        Ok(Err(error)) => {
            let _ = tray_thread.join();
            return Err(anyhow!("could not start tray message loop: {error}"));
        }
        Err(error) => {
            let _ = tray_thread.join();
            return Err(anyhow!("tray message loop stopped during startup: {error}"));
        }
    };

    let app = SettingsApp::new(SettingsLaunch {
        config,
        rules: std::mem::take(&mut rules),
        config_path: config_path.clone(),
        rules_path,
        library_dir,
        scene_dir,
        items,
        show_settings,
        command_tx: command_tx.clone(),
        ui_rx,
        visibility,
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
            .with_inner_size([960.0, 660.0])
            .with_min_inner_size([760.0, 520.0])
            .with_visible(show_settings),
        ..Default::default()
    };
    let creation_context = Arc::clone(&repaint_context);
    let result = eframe::run_native(
        "RustyWallpaper",
        native_options,
        Box::new(move |creation_context_arg| {
            crate::theme::apply(&creation_context_arg.egui_ctx);
            if let Ok(RawWindowHandle::Win32(handle)) =
                creation_context_arg.window_handle().map(|h| h.as_raw())
            {
                window_handle.store(handle.hwnd.get(), Ordering::Relaxed);
            }
            if let Ok(mut slot) = creation_context.lock() {
                *slot = Some(creation_context_arg.egui_ctx.clone());
            }
            Ok(Box::new(app))
        }),
    );
    let _ = command_tx.send(Command::Quit);
    if let Some(core) = core.lock().ok().and_then(|mut core| core.take()) {
        core.join()
            .map_err(|_| anyhow!("wallpaper core thread panicked"))?;
    }
    unsafe {
        wm::PostThreadMessageW(tray_thread_id, wm::WM_QUIT, WPARAM(0), LPARAM(0))
            .context("stopping tray message loop")?;
    }
    tray_thread
        .join()
        .map_err(|_| anyhow!("tray message loop thread panicked"))??;
    result.map_err(|error| anyhow!("running RustyWallpaper settings window: {error:?}"))
}

#[allow(clippy::too_many_arguments)]
fn tray_message_loop(
    menu_entries: Vec<(String, String, std::path::PathBuf)>,
    status_rx: Receiver<Status>,
    ui_tx: Sender<UiEvent>,
    command_tx: Sender<Command>,
    core: Arc<Mutex<Option<JoinHandle<()>>>>,
    visibility: Arc<AtomicBool>,
    repaint_context: Arc<Mutex<Option<egui::Context>>>,
    latest_status: Arc<Mutex<Status>>,
    window_handle: Arc<AtomicIsize>,
    ready_tx: SyncSender<std::result::Result<u32, String>>,
) -> Result<()> {
    let (tray, tray_menu, wallpaper_actions) = match create_tray(menu_entries) {
        Ok(tray) => tray,
        Err(error) => {
            let _ = ready_tx.send(Err(error.to_string()));
            return Err(error);
        }
    };
    let thread_id = unsafe { GetCurrentThreadId() };
    // Ensure this thread has a message queue before the status worker can post
    // the first wake-up message to it.
    let mut message = wm::MSG::default();
    unsafe {
        let _ = wm::PeekMessageW(&mut message, None, 0, 0, wm::PM_NOREMOVE);
    }

    let event_tx = ui_tx.clone();
    let actions = wallpaper_actions;
    let quit_tx = command_tx.clone();
    let quit_core = Arc::clone(&core);
    let event_visibility = Arc::clone(&visibility);
    let event_context = Arc::clone(&repaint_context);
    let event_status = Arc::clone(&latest_status);
    let event_window = Arc::clone(&window_handle);
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let id = event.id.0;
        match id.as_str() {
            PAUSE_ID => {
                let _ = quit_tx.send(Command::PauseWallpaper);
            }
            RESUME_ID => {
                let _ = quit_tx.send(Command::ResumeWallpaper);
            }
            SETTINGS_ID => {
                show_settings(
                    &event_tx,
                    UiEvent::OpenGeneral,
                    &event_visibility,
                    &event_context,
                    &event_status,
                    &event_window,
                );
            }
            WALLPAPER_ID => {
                show_settings(
                    &event_tx,
                    UiEvent::OpenLibrary,
                    &event_visibility,
                    &event_context,
                    &event_status,
                    &event_window,
                );
            }
            QUIT_ID => {
                let _ = quit_tx.send(Command::Quit);
                if let Some(core) = quit_core.lock().ok().and_then(|mut core| core.take()) {
                    let _ = core.join();
                }
                std::process::exit(0);
            }
            _ => {
                if let Some(path) = actions.get(&id) {
                    let _ = quit_tx.send(Command::StartWallpaper(path.clone()));
                }
            }
        }
    }));

    let event_tx = ui_tx.clone();
    let event_visibility = Arc::clone(&visibility);
    let event_context = Arc::clone(&repaint_context);
    let event_status = Arc::clone(&latest_status);
    let event_window = Arc::clone(&window_handle);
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
            show_settings(
                &event_tx,
                UiEvent::OpenGeneral,
                &event_visibility,
                &event_context,
                &event_status,
                &event_window,
            );
        }
    }));

    let pending_status = Arc::new(Mutex::new(VecDeque::new()));
    let worker_status = Arc::clone(&pending_status);
    let status_snapshot = Arc::clone(&latest_status);
    let status_worker = thread::Builder::new()
        .name("rusty-wallpaper-status".into())
        .spawn(move || {
            while let Ok(status) = status_rx.recv() {
                if let Ok(mut latest) = status_snapshot.lock() {
                    *latest = status.clone();
                } else {
                    break;
                }
                if let Ok(mut pending) = worker_status.lock() {
                    pending.push_back(status);
                } else {
                    break;
                }
                if unsafe { wm::PostThreadMessageW(thread_id, WM_APP_STATUS, WPARAM(0), LPARAM(0)) }
                    .is_err()
                {
                    break;
                }
            }
        });
    let status_worker = match status_worker {
        Ok(worker) => worker,
        Err(error) => {
            let _ = ready_tx.send(Err(error.to_string()));
            return Err(error.into());
        }
    };
    if ready_tx.send(Ok(thread_id)).is_err() {
        let _ = status_worker.join();
        return Ok(());
    }

    loop {
        let result = unsafe { wm::GetMessageW(&mut message, None, 0, 0) }.0;
        if result == 0 {
            break;
        }
        if result == -1 {
            return Err(anyhow!("GetMessageW failed in tray message loop"));
        }
        if message.message == WM_APP_STATUS {
            let latest = pending_status.lock().ok().and_then(|mut pending| {
                let latest = pending.pop_back();
                pending.clear();
                latest
            });
            if let Some(status) = latest {
                tray_menu.update(&status);
                if visibility.load(Ordering::Relaxed) {
                    let _ = ui_tx.send(UiEvent::Status(status));
                    request_repaint(&repaint_context);
                }
            }
        } else {
            unsafe {
                let _ = wm::TranslateMessage(&message);
                wm::DispatchMessageW(&message);
            }
        }
    }
    status_worker
        .join()
        .map_err(|_| anyhow!("tray status worker thread panicked"))?;
    drop(tray);
    Ok(())
}

fn create_tray(
    menu_entries: Vec<(String, String, std::path::PathBuf)>,
) -> Result<(TrayIcon, TrayMenuState, HashMap<String, std::path::PathBuf>)> {
    let status_item = MenuItem::with_id(STATUS_ID, "Status: Stopped", false, None);
    let pause_item = MenuItem::with_id(PAUSE_ID, "Pause", false, None);
    let resume_item = MenuItem::with_id(RESUME_ID, "Resume", false, None);
    let settings_item = MenuItem::with_id(SETTINGS_ID, "Settings…", true, None);
    let library_item = MenuItem::with_id(WALLPAPER_ID, "Wallpaper Library…", true, None);
    let change_menu = Submenu::new("Change Wallpaper", true);
    let mut wallpaper_actions = HashMap::new();
    for (id, title, path) in menu_entries {
        change_menu.append(&MenuItem::with_id(id.clone(), title, true, None))?;
        wallpaper_actions.insert(id, path);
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
    let icon_bytes = image::load_from_memory(include_bytes!("../assets/app.png"))?.into_rgba8();
    let icon_bytes =
        image::imageops::resize(&icon_bytes, 32, 32, image::imageops::FilterType::Lanczos3);
    let icon = Icon::from_rgba(icon_bytes.into_raw(), 32, 32)?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("RustyWallpaper")
        .with_menu(Box::new(menu))
        .with_icon(icon)
        .build()?;
    Ok((tray, tray_menu, wallpaper_actions))
}

fn show_settings(
    ui_tx: &Sender<UiEvent>,
    event: UiEvent,
    visibility: &AtomicBool,
    repaint_context: &Mutex<Option<egui::Context>>,
    latest_status: &Mutex<Status>,
    window_handle: &AtomicIsize,
) {
    visibility.store(true, Ordering::Relaxed);
    if let Ok(status) = latest_status.lock() {
        let _ = ui_tx.send(UiEvent::Status(status.clone()));
    }
    let _ = ui_tx.send(event);
    // A hidden window gets no redraws on Windows, so the UI loop would never
    // see the event above. Show the window from here to wake it.
    reveal_window(window_handle.load(Ordering::Relaxed));
    request_repaint(repaint_context);
}

fn reveal_window(handle: isize) {
    if handle == 0 {
        return;
    }
    let window = HWND(handle as *mut _);
    unsafe {
        let command = if wm::IsIconic(window).as_bool() {
            wm::SW_RESTORE
        } else {
            wm::SW_SHOW
        };
        let _ = wm::ShowWindow(window, command);
        let _ = wm::SetForegroundWindow(window);
    }
}

fn request_repaint(repaint_context: &Mutex<Option<egui::Context>>) {
    if let Ok(context) = repaint_context.lock() {
        if let Some(context) = context.as_ref() {
            context.request_repaint();
        }
    }
}

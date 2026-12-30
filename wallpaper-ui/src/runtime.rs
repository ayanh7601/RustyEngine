use crate::config::AppRules;
use crate::core::{Command, Status};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging as wm;

const HOST_POLL_INTERVAL: Duration = Duration::from_millis(200);
const WM_APP_PAUSE: u32 = wm::WM_APP + 1;
const WM_APP_RESUME: u32 = wm::WM_APP + 2;

pub(crate) struct WallpaperCore;

impl WallpaperCore {
    pub(crate) fn spawn(
        command_rx: Receiver<Command>,
        status_tx: Sender<Status>,
        config_path: PathBuf,
        rules_path: PathBuf,
    ) -> JoinHandle<()> {
        thread::spawn(move || run(command_rx, status_tx, config_path, rules_path))
    }
}

fn run(
    command_rx: Receiver<Command>,
    status_tx: Sender<Status>,
    config_path: PathBuf,
    rules_path: PathBuf,
) {
    let mut status = Status::Stopped;
    let mut child: Option<Child> = None;
    let mut active: Option<PathBuf> = None;
    let _ = status_tx.send(status.clone());

    loop {
        match command_rx.recv_timeout(HOST_POLL_INTERVAL) {
            Ok(Command::StartWallpaper(path)) => {
                stop_child(&mut child);
                active = Some(path.clone());
                status = match start_host(&path, &config_path, &rules_path) {
                    Ok(host) => {
                        child = Some(host);
                        Status::Playing { scene: path }
                    }
                    Err(reason) => {
                        tracing::error!(%reason, "could not start wallpaper host");
                        active = None;
                        Status::Failed { reason }
                    }
                };
                let _ = status_tx.send(status.clone());
            }
            Ok(Command::StopWallpaper) => {
                stop_child(&mut child);
                active = None;
                status = Status::Stopped;
                let _ = status_tx.send(status.clone());
            }
            Ok(Command::PauseWallpaper) => {
                if child.is_some() {
                    if let Err(error) = signal_host(WM_APP_PAUSE) {
                        tracing::error!(%error, "could not pause wallpaper host");
                    } else if active.is_some() {
                        status = Status::Paused {
                            reason: "user".into(),
                        };
                        let _ = status_tx.send(status.clone());
                    }
                } else {
                    tracing::error!("could not pause wallpaper: host window was not found");
                }
            }
            Ok(Command::ResumeWallpaper) => {
                if child.is_some() {
                    if let Err(error) = signal_host(WM_APP_RESUME) {
                        tracing::error!(%error, "could not resume wallpaper host");
                    } else if let Some(path) = active.clone() {
                        status = Status::Playing { scene: path };
                        let _ = status_tx.send(status.clone());
                    }
                } else {
                    tracing::error!("could not resume wallpaper: host window was not found");
                }
            }
            Ok(Command::UpdateConfig(next)) => {
                if let Err(error) = next.save_to(&config_path) {
                    tracing::error!(%error, "could not persist updated config");
                }
                restart_active(
                    &mut child,
                    &mut status,
                    &active,
                    &config_path,
                    &rules_path,
                    &status_tx,
                );
            }
            Ok(Command::UpdateAppRules(next)) => {
                if let Err(error) = AppRules::save_to(&rules_path, &next) {
                    tracing::error!(%error, "could not persist updated app rules");
                }
                restart_active(
                    &mut child,
                    &mut status,
                    &active,
                    &config_path,
                    &rules_path,
                    &status_tx,
                );
            }
            Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => {
                stop_child(&mut child);
                let _ = status_tx.send(Status::Stopped);
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(host) = child.as_mut() {
                    match host.try_wait() {
                        Ok(Some(exit)) => {
                            child = None;
                            active = None;
                            status = if exit.success() {
                                Status::Stopped
                            } else {
                                Status::Failed {
                                    reason: format!("wallpaper-host exited with {exit}"),
                                }
                            };
                            let _ = status_tx.send(status.clone());
                        }
                        Ok(None) => {}
                        Err(error) => {
                            child = None;
                            active = None;
                            status = Status::Failed {
                                reason: format!("could not check wallpaper-host: {error}"),
                            };
                            let _ = status_tx.send(status.clone());
                        }
                    }
                }
            }
        }
    }
}

fn restart_active(
    child: &mut Option<Child>,
    status: &mut Status,
    active: &Option<PathBuf>,
    config_path: &Path,
    rules_path: &Path,
    status_tx: &Sender<Status>,
) {
    let Some(path) = active.clone() else { return };
    stop_child(child);
    *status = match start_host(&path, config_path, rules_path) {
        Ok(host) => {
            *child = Some(host);
            Status::Playing { scene: path }
        }
        Err(reason) => Status::Failed { reason },
    };
    let _ = status_tx.send(status.clone());
}

fn signal_host(message: u32) -> Result<(), String> {
    let hwnd = unsafe { wm::FindWindowW(w!("RustyEngineWallpaper"), None) }
        .map_err(|error| error.to_string())?;
    unsafe { wm::PostMessageW(hwnd, message, WPARAM(0), LPARAM(0)) }
        .map_err(|error| error.to_string())
}

fn start_host(scene: &Path, config_path: &Path, rules_path: &Path) -> Result<Child, String> {
    let is_scene = scene.is_dir();
    if is_scene {
        wallpaper_render::load_scene_package(scene)
            .map_err(|error| format!("scene is not renderable: {error}"))?;
    } else if !matches!(
        scene
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "mp4"
            | "m4v"
            | "mov"
            | "avi"
            | "wmv"
            | "mkv"
            | "webm"
            | "gif"
            | "webp"
            | "png"
            | "jpg"
            | "jpeg"
            | "bmp"
    ) {
        return Err("this file format is not supported by the renderer".into());
    }

    let host = std::env::current_exe()
        .map_err(|error| format!("could not locate RustyWallpaper: {error}"))?
        .with_file_name("wallpaper-host.exe");
    if !host.is_file() {
        return Err(format!(
            "wallpaper-host.exe was not found beside the app ({})",
            host.display()
        ));
    }

    ProcessCommand::new(&host)
        .arg(if is_scene { "--scene" } else { "--media" })
        .arg(scene)
        .arg("--config")
        .arg(config_path)
        .arg("--app-rules")
        .arg(rules_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("could not launch {}: {error}", host.display()))
}

fn stop_child(child: &mut Option<Child>) {
    if let Some(mut host) = child.take() {
        if let Err(error) = host.kill() {
            tracing::debug!(%error, "wallpaper-host was already stopped");
        }
        let _ = host.wait();
    }
}

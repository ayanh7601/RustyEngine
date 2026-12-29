use crate::core::{Command, Status};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const HOST_POLL_INTERVAL: Duration = Duration::from_millis(200);

pub(crate) struct WallpaperCore;

impl WallpaperCore {
    pub(crate) fn spawn(
        command_rx: Receiver<Command>,
        status_tx: Sender<Status>,
    ) -> JoinHandle<()> {
        thread::spawn(move || run(command_rx, status_tx))
    }
}

fn run(command_rx: Receiver<Command>, status_tx: Sender<Status>) {
    let mut status = Status::Stopped;
    let mut child: Option<Child> = None;
    let _ = status_tx.send(status.clone());

    loop {
        match command_rx.recv_timeout(HOST_POLL_INTERVAL) {
            Ok(Command::StartWallpaper(scene)) => {
                stop_child(&mut child);
                match start_host(&scene) {
                    Ok(host) => {
                        child = Some(host);
                        status = Status::Playing { scene };
                    }
                    Err(reason) => {
                        tracing::error!(%reason, "could not start wallpaper host");
                        status = Status::Failed { reason };
                    }
                }
                let _ = status_tx.send(status.clone());
            }
            Ok(Command::StopWallpaper) => {
                stop_child(&mut child);
                status = Status::Stopped;
                let _ = status_tx.send(status.clone());
            }
            Ok(Command::PauseWallpaper) => {
                tracing::warn!("tray pause is not connected to wallpaper-host yet");
            }
            Ok(Command::ResumeWallpaper) => {
                tracing::warn!("tray resume is not connected to wallpaper-host yet");
            }
            Ok(Command::UpdateConfig(_) | Command::UpdateAppRules(_)) => {}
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

fn start_host(scene: &std::path::Path) -> Result<Child, String> {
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
        .map_err(|error| format!("could not locate RustyEngine: {error}"))?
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

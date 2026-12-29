use crate::config::{AppRule, Config};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::{self, JoinHandle};

#[derive(Debug, Clone)]
pub enum Command {
    StartWallpaper(PathBuf),
    StopWallpaper,
    PauseWallpaper,
    ResumeWallpaper,
    UpdateConfig(Config),
    UpdateAppRules(Vec<AppRule>),
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Playing { scene: PathBuf },
    Paused { reason: String },
    GameModeExit,
    Failed { reason: String },
}

#[derive(Debug, Clone)]
pub struct CoreSnapshot {
    pub status: Status,
    pub config: Config,
    pub app_rules: Vec<AppRule>,
}

pub struct CoreStub {
    status: Status,
    config: Config,
    app_rules: Vec<AppRule>,
    active_scene: Option<PathBuf>,
    command_rx: Receiver<Command>,
    status_tx: Sender<Status>,
}

impl CoreStub {
    pub fn spawn(
        config: Config,
        command_rx: Receiver<Command>,
        status_tx: Sender<Status>,
    ) -> JoinHandle<CoreSnapshot> {
        thread::spawn(move || {
            Self {
                status: Status::Stopped,
                config,
                app_rules: Vec::new(),
                active_scene: None,
                command_rx,
                status_tx,
            }
            .run()
        })
    }

    fn run(mut self) -> CoreSnapshot {
        let _ = self.status_tx.send(self.status.clone());
        while let Ok(command) = self.command_rx.recv() {
            tracing::info!(?command, "core stub received command");
            match command {
                Command::StartWallpaper(scene) => {
                    self.active_scene = Some(scene.clone());
                    self.status = Status::Playing { scene };
                }
                Command::StopWallpaper => {
                    self.active_scene = None;
                    self.status = Status::Stopped;
                }
                Command::PauseWallpaper => {
                    if self.active_scene.is_some() {
                        self.status = Status::Paused {
                            reason: "user".into(),
                        };
                    }
                }
                Command::ResumeWallpaper => {
                    if let Some(scene) = self.active_scene.clone() {
                        self.status = Status::Playing { scene };
                    }
                }
                Command::UpdateConfig(config) => self.config = config,
                Command::UpdateAppRules(rules) => self.app_rules = rules,
                Command::Quit => {
                    self.active_scene = None;
                    self.status = Status::Stopped;
                    let _ = self.status_tx.send(self.status.clone());
                    break;
                }
            }
            let _ = self.status_tx.send(self.status.clone());
        }
        CoreSnapshot {
            status: self.status,
            config: self.config,
            app_rules: self.app_rules,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppRuleType, PauseAlgorithm};
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::Duration;

    fn start_core() -> (Sender<Command>, Receiver<Status>, JoinHandle<CoreSnapshot>) {
        let (command_tx, command_rx) = channel();
        let (status_tx, status_rx) = channel();
        let join = CoreStub::spawn(Config::default(), command_rx, status_tx);
        (command_tx, status_rx, join)
    }

    fn status(rx: &Receiver<Status>) -> Status {
        rx.recv_timeout(Duration::from_secs(2))
            .expect("core status")
    }

    #[test]
    fn start_wallpaper_transitions_to_playing() {
        let (tx, rx, join) = start_core();
        assert_eq!(status(&rx), Status::Stopped);
        let scene = PathBuf::from("scene");
        tx.send(Command::StartWallpaper(scene.clone())).unwrap();
        assert_eq!(status(&rx), Status::Playing { scene });
        tx.send(Command::Quit).unwrap();
        let _ = status(&rx);
        join.join().unwrap();
    }

    #[test]
    fn pause_then_resume_roundtrips_status() {
        let (tx, rx, join) = start_core();
        let _ = status(&rx);
        tx.send(Command::StartWallpaper(PathBuf::from("scene")))
            .unwrap();
        assert_eq!(
            status(&rx),
            Status::Playing {
                scene: PathBuf::from("scene")
            }
        );
        tx.send(Command::PauseWallpaper).unwrap();
        assert_eq!(
            status(&rx),
            Status::Paused {
                reason: "user".into()
            }
        );
        tx.send(Command::ResumeWallpaper).unwrap();
        assert_eq!(
            status(&rx),
            Status::Playing {
                scene: PathBuf::from("scene")
            }
        );
        tx.send(Command::Quit).unwrap();
        let _ = status(&rx);
        join.join().unwrap();
    }

    #[test]
    fn update_config_updates_state() {
        let (tx, rx, join) = start_core();
        let _ = status(&rx);
        let config = Config {
            pause_algorithm: PauseAlgorithm::Off,
            ..Config::default()
        };
        tx.send(Command::UpdateConfig(config.clone())).unwrap();
        let _ = status(&rx);
        tx.send(Command::Quit).unwrap();
        let _ = status(&rx);
        assert_eq!(join.join().unwrap().config, config);
    }

    #[test]
    fn update_app_rules_updates_state() {
        let (tx, rx, join) = start_core();
        let _ = status(&rx);
        let rules = vec![AppRule {
            path: "game.exe".into(),
            rule: AppRuleType::Pause,
        }];
        tx.send(Command::UpdateAppRules(rules.clone())).unwrap();
        let _ = status(&rx);
        tx.send(Command::Quit).unwrap();
        let _ = status(&rx);
        assert_eq!(join.join().unwrap().app_rules, rules);
    }

    #[test]
    fn quit_breaks_loop() {
        let (tx, rx, join) = start_core();
        let _ = status(&rx);
        tx.send(Command::Quit).unwrap();
        assert_eq!(status(&rx), Status::Stopped);
        assert!(join.join().is_ok());
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(10)),
            Err(RecvTimeoutError::Disconnected)
        ));
    }
}

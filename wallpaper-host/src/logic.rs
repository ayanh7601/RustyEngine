//! Platform-independent parts of the host.
#![cfg_attr(not(windows), allow(dead_code))]

use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use wallpaper_pause::{AppAction, AppRule, PauseConfig, PauseDecision, Strategy};

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub run_for: Option<Duration>,
    pub debug: bool,
    pub no_wgpu: bool,
    pub scene: Option<PathBuf>,
    pub media: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub app_rules: Option<PathBuf>,
}

impl Args {
    pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut out = Self::default();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--debug" => out.debug = true,
                "--no-wgpu" => out.no_wgpu = true,
                "--scene" => {
                    let path = args.next().ok_or("--scene needs a directory path")?;
                    if path.starts_with("--") {
                        return Err("--scene needs a directory path".into());
                    }
                    out.scene = Some(PathBuf::from(path));
                }
                "--media" => {
                    let path = args.next().ok_or("--media needs a file path")?;
                    if path.starts_with("--") {
                        return Err("--media needs a file path".into());
                    }
                    out.media = Some(PathBuf::from(path));
                }
                "--config" => {
                    let path = args.next().ok_or("--config needs a file path")?;
                    if path.starts_with("--") {
                        return Err("--config needs a file path".into());
                    }
                    out.config = Some(PathBuf::from(path));
                }
                "--app-rules" => {
                    let path = args.next().ok_or("--app-rules needs a file path")?;
                    if path.starts_with("--") {
                        return Err("--app-rules needs a file path".into());
                    }
                    out.app_rules = Some(PathBuf::from(path));
                }
                "--run-for-seconds" => {
                    let secs = args
                        .next()
                        .and_then(|v| v.parse().ok())
                        .ok_or("--run-for-seconds needs a whole number")?;
                    out.run_for = Some(Duration::from_secs(secs));
                }
                other => return Err(format!("unknown argument: {other}")),
            }
        }
        if out.scene.is_some() && out.media.is_some() {
            return Err("--scene and --media cannot be used together".into());
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
enum ConfigAlgorithm {
    Foreground,
    AllProcess,
    Direct3d,
    #[default]
    Grid,
    Off,
}

#[derive(Debug, Deserialize)]
struct ConfigFile {
    #[serde(default)]
    pause_algorithm: ConfigAlgorithm,
    #[serde(default = "default_true")]
    battery_pause: bool,
    #[serde(default = "default_true")]
    hardware_acceleration: bool,
    #[serde(default = "default_poll_ms")]
    poll_interval_ms: u32,
}

impl Default for ConfigFile {
    fn default() -> Self {
        Self {
            pause_algorithm: ConfigAlgorithm::default(),
            battery_pause: true,
            hardware_acceleration: true,
            poll_interval_ms: default_poll_ms(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct AppRulesFile {
    #[serde(default)]
    rules: Vec<AppRuleFile>,
}

#[derive(Debug, Deserialize)]
struct AppRuleFile {
    path: String,
    rule: String,
}

#[derive(Debug)]
pub struct LoadedPauseConfig {
    pub config: PauseConfig,
    pub enabled: bool,
    pub hardware_acceleration: bool,
    pub poll_interval: Duration,
}

pub fn load_pause_config(args: &Args) -> Result<LoadedPauseConfig, String> {
    let file = match args.config.as_deref() {
        Some(path) => {
            let contents = std::fs::read_to_string(path)
                .map_err(|error| format!("could not read config {}: {error}", path.display()))?;
            toml::from_str::<ConfigFile>(&contents)
                .map_err(|error| format!("could not parse config {}: {error}", path.display()))?
        }
        None => ConfigFile::default(),
    };
    let strategy = pause_strategy(file.pause_algorithm);
    let app_rules = match args.app_rules.as_deref() {
        Some(path) => {
            let contents = std::fs::read_to_string(path)
                .map_err(|error| format!("could not read app rules {}: {error}", path.display()))?;
            let parsed = toml::from_str::<AppRulesFile>(&contents).map_err(|error| {
                format!("could not parse app rules {}: {error}", path.display())
            })?;
            parsed
                .rules
                .into_iter()
                .filter_map(|rule| {
                    let app_name = rule.path.rsplit(['\\', '/']).next()?.to_owned();
                    let action = match rule.rule.as_str() {
                        "pause" => AppAction::Pause,
                        "ignore" => AppAction::Ignore,
                        _ => return None,
                    };
                    Some(AppRule { app_name, action })
                })
                .collect()
        }
        None => Vec::new(),
    };
    Ok(LoadedPauseConfig {
        config: PauseConfig {
            strategy,
            battery_pause: file.battery_pause,
            app_rules,
            ..PauseConfig::default()
        },
        enabled: file.pause_algorithm != ConfigAlgorithm::Off,
        hardware_acceleration: file.hardware_acceleration,
        poll_interval: Duration::from_millis(u64::from(file.poll_interval_ms.clamp(50, 10_000))),
    })
}

fn default_true() -> bool {
    true
}

fn default_poll_ms() -> u32 {
    250
}

fn pause_strategy(algorithm: ConfigAlgorithm) -> Strategy {
    match algorithm {
        ConfigAlgorithm::Foreground => Strategy::ForegroundProcess,
        ConfigAlgorithm::AllProcess => Strategy::AllProcess,
        ConfigAlgorithm::Direct3d => Strategy::GameMode,
        ConfigAlgorithm::Grid | ConfigAlgorithm::Off => Strategy::Grid,
    }
}

/// Whether the host's window, which covers `display`, should stop painting.
pub fn is_paused(decision: &PauseDecision, display: &str) -> bool {
    match decision {
        PauseDecision::PauseAll => true,
        PauseDecision::PlayAll => false,
        PauseDecision::PerDisplay(map) => map.get(display).copied().unwrap_or(false),
    }
}

/// Smooth hue cycle, one turn every 360 frames. Returns (r, g, b).
pub fn color(frame: u64) -> (u8, u8, u8) {
    let hue = (frame % 360) as u32;
    let ramp = ((hue % 60) * 255 / 60) as u8;
    match hue / 60 {
        0 => (255, ramp, 0),
        1 => (255 - ramp, 255, 0),
        2 => (0, 255, ramp),
        3 => (0, 255 - ramp, 255),
        4 => (ramp, 0, 255),
        _ => (255, 0, 255 - ramp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        Args::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_flags_and_rejects_bad_input() {
        let args = parse(&["--run-for-seconds", "3", "--debug"]).unwrap();
        assert_eq!(args.run_for, Some(Duration::from_secs(3)));
        assert!(args.debug);
        let args = parse(&["--scene", "scenes/aurora", "--no-wgpu"]).unwrap();
        assert_eq!(args.scene, Some(PathBuf::from("scenes/aurora")));
        assert!(args.no_wgpu);
        let args = parse(&["--media", "wallpapers/loop.gif"]).unwrap();
        assert_eq!(args.media, Some(PathBuf::from("wallpapers/loop.gif")));
        let args = parse(&["--config", "config.toml", "--app-rules", "app_rules.toml"]).unwrap();
        assert_eq!(args.config, Some(PathBuf::from("config.toml")));
        assert_eq!(args.app_rules, Some(PathBuf::from("app_rules.toml")));
        assert!(parse(&["--scene"]).is_err());
        assert!(parse(&["--media"]).is_err());
        assert!(parse(&["--media", "--no-wgpu"]).is_err());
        assert!(parse(&["--scene", "--no-wgpu"]).is_err());
        assert!(parse(&["--run-for-seconds"]).is_err());
        assert!(parse(&["--nope"]).is_err());
    }

    #[test]
    fn pause_follows_the_host_display_only() {
        let decision = PauseDecision::PerDisplay([("B".to_string(), true)].into());
        assert!(is_paused(&decision, "B"));
        assert!(!is_paused(&decision, "A"));
        assert!(is_paused(&PauseDecision::PauseAll, "A"));
        assert!(!is_paused(&PauseDecision::PlayAll, "A"));
    }

    #[test]
    fn config_algorithm_maps_to_pause_strategy() {
        let cases = [
            (ConfigAlgorithm::Grid, Strategy::Grid),
            (ConfigAlgorithm::Foreground, Strategy::ForegroundProcess),
            (ConfigAlgorithm::AllProcess, Strategy::AllProcess),
            (ConfigAlgorithm::Direct3d, Strategy::GameMode),
        ];
        for (algorithm, expected) in cases {
            assert_eq!(pause_strategy(algorithm), expected);
        }
    }

    #[test]
    fn hardware_acceleration_defaults_to_enabled() {
        assert!(
            load_pause_config(&Args::default())
                .unwrap()
                .hardware_acceleration
        );
    }

    #[test]
    fn old_config_without_hardware_acceleration_defaults_to_enabled() {
        let root =
            std::env::temp_dir().join(format!("wallpaper-host-old-config-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let config_path = root.join("config.toml");
        std::fs::write(&config_path, r#"pause_algorithm = "grid""#).unwrap();
        let loaded = load_pause_config(&Args {
            config: Some(config_path),
            ..Args::default()
        })
        .unwrap();
        assert!(loaded.hardware_acceleration);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn loads_config_and_app_rules_from_files() {
        let root =
            std::env::temp_dir().join(format!("wallpaper-host-config-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let config_path = root.join("config.toml");
        let rules_path = root.join("app_rules.toml");
        std::fs::write(
            &config_path,
            r#"pause_algorithm = "direct3d"
battery_pause = false
hardware_acceleration = false
poll_interval_ms = 777
"#,
        )
        .unwrap();
        std::fs::write(
            &rules_path,
            r#"[[rules]]
path = "C:\\Games\\game.exe"
rule = "pause"
"#,
        )
        .unwrap();
        let loaded = load_pause_config(&Args {
            config: Some(config_path),
            app_rules: Some(rules_path),
            ..Args::default()
        })
        .unwrap();
        assert_eq!(loaded.config.strategy, Strategy::GameMode);
        assert!(!loaded.config.battery_pause);
        assert!(!loaded.hardware_acceleration);
        assert_eq!(loaded.poll_interval, Duration::from_millis(777));
        assert_eq!(loaded.config.app_rules.len(), 1);
        assert_eq!(loaded.config.app_rules[0].app_name, "game.exe");
        assert_eq!(loaded.config.app_rules[0].action, AppAction::Pause);
        std::fs::remove_dir_all(root).unwrap();
    }
}

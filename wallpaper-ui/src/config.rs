use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Config {
    /// Path to the active wallpaper (video file, shader scene dir, or image).
    pub wallpaper: Option<PathBuf>,
    /// Pause algorithm: foreground, all_process, direct3d, grid, off.
    #[serde(default)]
    pub pause_algorithm: PauseAlgorithm,
    /// Pause while a game is running.
    #[serde(default)]
    pub game_mode: bool,
    #[serde(default = "default_true")]
    pub game_mode_borderless: bool,
    /// Executable names always treated as games.
    #[serde(default)]
    pub games: Vec<String>,
    #[serde(default)]
    pub battery_saver_pause: bool,
    #[serde(default)]
    pub remote_desktop_pause: bool,
    /// How long the screen must stay clear before playback resumes.
    #[serde(default = "default_resume_delay")]
    pub resume_delay_ms: u32,
    /// Start at login.
    #[serde(default)]
    pub start_on_boot: bool,
    #[serde(default)]
    pub theme: ThemeChoice,
    #[serde(default)]
    pub debug_mode: bool,
    /// Pause on battery power.
    #[serde(default = "default_true")]
    pub battery_pause: bool,
    /// Mute audio.
    #[serde(default = "default_true")]
    pub mute: bool,
    /// Use hardware video decoding when Windows provides it.
    #[serde(default = "default_true")]
    pub hardware_acceleration: bool,
    /// Poll interval for pause checks, in milliseconds.
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wallpaper: None,
            pause_algorithm: PauseAlgorithm::default(),
            game_mode: false,
            game_mode_borderless: true,
            games: Vec::new(),
            battery_saver_pause: false,
            remote_desktop_pause: false,
            resume_delay_ms: default_resume_delay(),
            start_on_boot: false,
            theme: ThemeChoice::System,
            debug_mode: false,
            battery_pause: true,
            mute: true,
            hardware_acceleration: default_true(),
            poll_interval_ms: default_poll_ms(),
        }
    }
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        ProjectDirs::from("", "", "RustyWallpaper")
            .map(|dirs| dirs.config_dir().join("config.toml"))
    }

    pub fn load() -> Self {
        Self::path().map_or_else(Self::default, |path| Self::load_from(&path))
    }

    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Self>(&text) {
                Ok(mut config) => {
                    if config.pause_algorithm == PauseAlgorithm::Direct3d {
                        config.pause_algorithm = PauseAlgorithm::Grid;
                        config.game_mode = true;
                    }
                    config
                }
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "malformed config; using defaults");
                    Self::default()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not read config; using defaults");
                Self::default()
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path().context("cannot determine RustyWallpaper config directory")?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        save_toml(path, self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PauseAlgorithm {
    Foreground,
    AllProcess,
    Direct3d,
    #[default]
    Grid,
    Off,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppRule {
    /// Full path or executable name (e.g. `C:\Games\cs2.exe` or `cs2.exe`).
    pub path: String,
    /// What to do when this app is running/foreground.
    pub rule: AppRuleType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppRuleType {
    Pause,
    Ignore,
}

pub struct AppRules;

#[derive(Serialize, Deserialize)]
struct AppRulesFile {
    rules: Vec<AppRule>,
}

impl AppRules {
    pub fn path() -> Option<PathBuf> {
        Config::path().map(|path| path.with_file_name("app_rules.toml"))
    }

    pub fn path_for_config(config_path: &Path) -> PathBuf {
        config_path.with_file_name("app_rules.toml")
    }

    pub fn load() -> Vec<AppRule> {
        Self::path().map_or_else(Vec::new, |path| Self::load_from(&path))
    }

    pub fn load_from(path: &Path) -> Vec<AppRule> {
        match std::fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<AppRulesFile>(&text) {
                Ok(file) => file.rules,
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "malformed app rules; using empty rules");
                    Vec::new()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not read app rules; using empty rules");
                Vec::new()
            }
        }
    }

    pub fn save(rules: &[AppRule]) -> Result<()> {
        let path = Self::path().context("cannot determine RustyWallpaper config directory")?;
        Self::save_to(&path, rules)
    }

    pub fn save_to(path: &Path, rules: &[AppRule]) -> Result<()> {
        save_toml(
            path,
            &AppRulesFile {
                rules: rules.to_vec(),
            },
        )
    }
}

fn save_toml<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating config directory {}", parent.display()))?;
    }
    let text = toml::to_string_pretty(value).context("serializing TOML config")?;
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}

fn default_resume_delay() -> u32 {
    500
}

fn default_true() -> bool {
    true
}

fn default_poll_ms() -> u32 {
    250
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "rusty-wallpaper-config-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn config_roundtrip_serializes_correctly() {
        let dir = TempDir::new();
        let path = dir.0.join("config.toml");
        let config = Config {
            wallpaper: Some(PathBuf::from("scenes/aurora")),
            pause_algorithm: PauseAlgorithm::Grid,
            game_mode: true,
            game_mode_borderless: true,
            games: vec!["cs2.exe".into()],
            battery_saver_pause: true,
            remote_desktop_pause: true,
            resume_delay_ms: 900,
            start_on_boot: true,
            theme: ThemeChoice::Dark,
            debug_mode: true,
            battery_pause: false,
            mute: false,
            hardware_acceleration: false,
            poll_interval_ms: 500,
        };
        config.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path), config);

        let defaults_path = dir.0.join("defaults.toml");
        Config::default().save_to(&defaults_path).unwrap();
        assert_eq!(Config::load_from(&defaults_path), Config::default());
    }

    #[test]
    fn missing_config_returns_defaults() {
        let dir = TempDir::new();
        assert_eq!(
            Config::load_from(&dir.0.join("missing.toml")),
            Config::default()
        );
    }

    #[test]
    fn hardware_acceleration_defaults_to_enabled_for_existing_configs() {
        let config: Config = toml::from_str(r#"pause_algorithm = "grid""#).unwrap();
        assert!(config.hardware_acceleration);
    }

    #[test]
    fn malformed_config_returns_defaults_with_warning() {
        let dir = TempDir::new();
        let path = dir.0.join("config.toml");
        std::fs::write(&path, "[this is not valid").unwrap();
        assert_eq!(Config::load_from(&path), Config::default());
    }

    #[test]
    fn pause_algorithm_serializes_as_snake_case() {
        assert!(toml::to_string(&Config::default())
            .unwrap()
            .contains("pause_algorithm = \"grid\""));
        assert_eq!(
            serde_json::to_string(&PauseAlgorithm::Grid).unwrap(),
            "\"grid\""
        );
    }

    #[test]
    fn app_rules_roundtrip_preserves_paths_and_types() {
        let dir = TempDir::new();
        let path = dir.0.join("app_rules.toml");
        let rules = vec![
            AppRule {
                path: r"C:\Games\cs2.exe".into(),
                rule: AppRuleType::Pause,
            },
            AppRule {
                path: "editor.exe".into(),
                rule: AppRuleType::Ignore,
            },
        ];
        AppRules::save_to(&path, &rules).unwrap();
        assert_eq!(AppRules::load_from(&path), rules);
    }

    #[test]
    fn default_pause_algorithm_is_grid() {
        assert_eq!(Config::default().pause_algorithm, PauseAlgorithm::Grid);
    }
}

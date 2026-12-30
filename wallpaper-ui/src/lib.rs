pub mod config;
pub mod core;
pub mod format;
pub mod library;

#[cfg(windows)]
mod runtime;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;

pub use config::{AppRule, AppRuleType, AppRules, Config, PauseAlgorithm};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub show_settings: bool,
    pub start_hidden: bool,
    pub config_path: Option<std::path::PathBuf>,
}

#[cfg(windows)]
pub fn run(options: LaunchOptions) -> anyhow::Result<()> {
    tray::run(options)
}

#[cfg(not(windows))]
pub fn run(_options: LaunchOptions) -> anyhow::Result<()> {
    anyhow::bail!("the RustyWallpaper tray UI only runs on Windows")
}

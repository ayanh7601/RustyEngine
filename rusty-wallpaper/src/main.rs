#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{bail, Result};
use std::path::PathBuf;
use tracing::Level;
use wallpaper_ui::LaunchOptions;

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    show_settings: bool,
    start_hidden: bool,
    config_path: Option<PathBuf>,
    list_commands: bool,
    console: Option<PathBuf>,
}

impl Args {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut parsed = Self::default();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--settings" => parsed.show_settings = true,
                "--start-hidden" => parsed.start_hidden = true,
                "--list-commands" => parsed.list_commands = true,
                "--console" => parsed.console = args.next().map(PathBuf::from),
                "--config" => {
                    let path = args
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("--config needs a path"))?;
                    if path.starts_with("--") {
                        bail!("--config needs a path");
                    }
                    parsed.config_path = Some(PathBuf::from(path));
                }
                other => bail!("unknown argument: {other}"),
            }
        }
        Ok(parsed)
    }
}

const COMMANDS: &[&str] = &[
    "start",
    "stop",
    "pause",
    "resume",
    "update-config",
    "update-app-rules",
    "quit",
];

fn main() -> Result<()> {
    let args = Args::parse(std::env::args().skip(1))?;
    if args.list_commands {
        println!("Supported commands:");
        for command in COMMANDS {
            println!("{command}");
        }
        return Ok(());
    }
    #[cfg(windows)]
    if let Some(host_log) = &args.console {
        return Ok(wallpaper_ui::run_console(host_log)?);
    }
    init_logging();
    wallpaper_ui::run(LaunchOptions {
        show_settings: args.show_settings,
        start_hidden: args.start_hidden,
        config_path: args.config_path,
    })
}

/// Logs go to a file the debug console can follow.
fn init_logging() {
    let builder = tracing_subscriber::fmt()
        .with_max_level(Level::INFO)
        .with_ansi(false);
    #[cfg(windows)]
    let file = std::fs::File::create(wallpaper_ui::app_log());
    #[cfg(not(windows))]
    let file: std::io::Result<std::fs::File> = Err(std::io::ErrorKind::Unsupported.into());
    match file {
        Ok(file) => builder.with_writer(std::sync::Arc::new(file)).init(),
        Err(_) => builder.with_writer(std::io::stderr).init(),
    }
    std::panic::set_hook(Box::new(|info| tracing::error!("crash: {info}")));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args> {
        Args::parse(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn parses_config_flag() {
        assert_eq!(
            parse(&["--config", "alternate.toml"]).unwrap().config_path,
            Some(PathBuf::from("alternate.toml"))
        );
    }

    #[test]
    fn rejects_missing_value() {
        assert!(parse(&["--config"]).is_err());
        assert!(parse(&["--config", "--settings"]).is_err());
    }
}

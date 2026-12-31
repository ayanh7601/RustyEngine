//! Platform-independent parts of the host.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub run_for: Option<Duration>,
    pub debug: bool,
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
                "--scene" => return Err("--scene is supported by wallpaper-shader-host.exe".into()),
                "--no-wgpu" => {
                    return Err("--no-wgpu is supported by wallpaper-shader-host.exe".into())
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
        if out.media.is_none() {
            return Err("wallpaper-host needs --media <file>".into());
        }
        Ok(out)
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
        let args = parse(&["--run-for-seconds", "3", "--debug", "--media", "a.mp4"]).unwrap();
        assert_eq!(args.run_for, Some(Duration::from_secs(3)));
        assert!(args.debug);
        let args = parse(&["--media", "wallpapers/loop.gif"]).unwrap();
        assert_eq!(args.media, Some(PathBuf::from("wallpapers/loop.gif")));
        let args = parse(&[
            "--config",
            "config.toml",
            "--app-rules",
            "app_rules.toml",
            "--media",
            "a.mp4",
        ])
        .unwrap();
        assert_eq!(args.config, Some(PathBuf::from("config.toml")));
        assert_eq!(args.app_rules, Some(PathBuf::from("app_rules.toml")));
        assert!(parse(&["--media"]).is_err());
        assert!(parse(&["--scene", "scenes/aurora"])
            .unwrap_err()
            .contains("wallpaper-shader-host"));
        assert!(parse(&["--no-wgpu"])
            .unwrap_err()
            .contains("wallpaper-shader-host"));
        assert!(parse(&[]).is_err());
        assert!(parse(&["--run-for-seconds"]).is_err());
        assert!(parse(&["--nope"]).is_err());
    }
}

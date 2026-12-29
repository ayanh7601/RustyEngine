//! Platform-independent parts of the host.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::PathBuf;
use std::time::Duration;
use wallpaper_pause::PauseDecision;

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub run_for: Option<Duration>,
    pub debug: bool,
    pub no_wgpu: bool,
    pub scene: Option<PathBuf>,
    pub media: Option<PathBuf>,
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
}

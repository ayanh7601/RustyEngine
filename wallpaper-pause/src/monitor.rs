//! Runs inside a host: polls, delays resuming, and talks to the app through
//! two small files beside the config. (The host's window becomes a child of
//! the desktop, so the app cannot find it to send it messages.)

#![cfg_attr(not(windows), allow(dead_code))]

use crate::settings::Settings;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const USER_PAUSE: &str = "paused by you";

fn request_file(config: &Path) -> PathBuf {
    config.with_file_name("pause.request")
}

fn status_file(config: &Path) -> PathBuf {
    config.with_file_name("pause.status")
}

/// App side: hold the wallpaper paused, or release it.
pub fn request_pause(config: &Path, pause: bool) -> std::io::Result<()> {
    if pause {
        return std::fs::write(request_file(config), "");
    }
    match std::fs::remove_file(request_file(config)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// App side: why the host is paused. Empty means playing.
pub fn read_status(config: &Path) -> String {
    std::fs::read_to_string(status_file(config)).unwrap_or_default()
}

pub fn clear_status(config: &Path) {
    let _ = std::fs::remove_file(status_file(config));
}

/// Pauses at once, resumes only after the screen has stayed clear.
#[derive(Default)]
struct Latch {
    reason: Option<String>,
    clear_since: Option<Instant>,
}

impl Latch {
    fn update(&mut self, now: Instant, found: Option<String>, delay: Duration) {
        if found.is_some() {
            self.reason = found;
            self.clear_since = None;
        } else if self.reason.is_some() {
            let by_user = self.reason.as_deref() == Some(USER_PAUSE);
            let since = *self.clear_since.get_or_insert(now);
            if by_user || now.duration_since(since) >= delay {
                *self = Self::default();
            }
        }
    }
}

pub struct Monitor {
    settings: Settings,
    config: Option<PathBuf>,
    display: String,
    latch: Latch,
    automatic: Option<String>,
    ticked: Option<Instant>,
    scanned: Option<Instant>,
    reported: Option<String>,
}

impl Monitor {
    pub fn new(settings: Settings, config: Option<PathBuf>, display: String) -> Self {
        Self {
            settings,
            config,
            display,
            latch: Latch::default(),
            automatic: None,
            ticked: None,
            scanned: None,
            reported: None,
        }
    }

    /// Call every frame. Returns whether playback should be paused.
    #[cfg(windows)]
    pub fn poll(&mut self) -> bool {
        let now = Instant::now();
        // The user's button must stay responsive with a slow poll interval.
        let tick = Duration::from_millis(u64::from(self.settings.poll_interval_ms.min(200)));
        if self.ticked.is_some_and(|at| now.duration_since(at) < tick) {
            return self.latch.reason.is_some();
        }
        self.ticked = Some(now);
        let interval = Duration::from_millis(u64::from(self.settings.poll_interval_ms));
        if self
            .scanned
            .is_none_or(|at| now.duration_since(at) >= interval)
        {
            let snapshot = crate::adapter::collect_snapshot();
            self.automatic = crate::evaluate(&snapshot, &self.settings, &self.display);
            self.scanned = Some(now);
        }
        let by_user = self
            .config
            .as_deref()
            .is_some_and(|config| request_file(config).exists());
        let found = if by_user {
            Some(USER_PAUSE.to_owned())
        } else {
            self.automatic.clone()
        };
        let delay = Duration::from_millis(u64::from(self.settings.resume_delay_ms));
        self.latch.update(now, found, delay);

        let status = self.latch.reason.clone().unwrap_or_default();
        if self.reported.as_ref() != Some(&status) {
            // The smoke tests look for this line.
            let paused = !status.is_empty();
            tracing::info!("pause decision: paused={paused} reason={status:?}");
            if let Some(config) = &self.config {
                if let Err(error) = std::fs::write(status_file(config), &status) {
                    tracing::warn!(%error, "could not report pause status");
                }
            }
            self.reported = Some(status);
        }
        self.latch.reason.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_waits_except_after_a_user_pause() {
        let (start, delay) = (Instant::now(), Duration::from_millis(500));
        let mut latch = Latch::default();
        latch.update(start, Some("game".into()), delay);
        latch.update(start, None, delay);
        assert!(latch.reason.is_some());
        latch.update(start + delay, None, delay);
        assert!(latch.reason.is_none());
        latch.update(start, Some(USER_PAUSE.into()), delay);
        latch.update(start, None, delay);
        assert!(latch.reason.is_none());
    }
}

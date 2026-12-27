use std::collections::HashMap;

pub type MonitorId = String;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug)]
pub struct DisplaySnapshot {
    pub id: MonitorId,
    /// Full display, including the taskbar.
    pub display_rect: Rect,
    /// Excludes the taskbar. Grid tiles use this.
    pub working_area: Rect,
}

#[derive(Clone, Debug)]
pub struct WindowSnapshot {
    pub hwnd: u64,
    pub rect: Rect,
    pub monitor: MonitorId,
    pub is_visible: bool,
    pub is_cloaked: bool,
    pub is_layered: bool,
    pub is_minimized: bool,
    pub is_tool_window: bool,
    pub is_noactivate: bool,
    pub is_appwindow: bool,
    pub has_valid_rect: bool,
    pub has_title: bool,
    pub is_top_level: bool,
    pub is_maximized: bool,
    /// Basename, e.g. "chrome.exe". Empty if unknown.
    pub process_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotificationState {
    RunningD3dFullScreen,
    Other,
}

#[derive(Clone, Debug, Default)]
pub struct SystemSnapshot {
    pub foreground_hwnd: Option<u64>,
    pub foreground_process: Option<String>,
    pub ac_online: bool,
    pub battery_saver_on: bool,
    pub is_remote_session: bool,
    /// `None` means the query failed.
    pub notification_state: Option<NotificationState>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub displays: Vec<DisplaySnapshot>,
    pub windows: Vec<WindowSnapshot>,
    pub system: SystemSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Strategy {
    Grid,
    AllProcess,
    ForegroundProcess,
    GameMode,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Arrangement {
    Per,
    Span,
    Duplicate,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DisplayPause {
    Per,
    All,
}

/// `Ignore` and `Kill` are not supported by the evaluator.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AppAction {
    Pause,
    Ignore,
    Kill,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AppRule {
    pub app_name: String,
    pub action: AppAction,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PauseConfig {
    pub strategy: Strategy,
    pub arrangement: Arrangement,
    pub display_pause: DisplayPause,
    pub tile_size: u32,
    /// Largest uncovered fraction that still pauses.
    pub threshold: f32,
    pub battery_pause: bool,
    pub battery_saver_pause: bool,
    pub remote_desktop_pause: bool,
    pub focused_app_pause: bool,
    pub fullscreen_pause: bool,
    pub app_rules: Vec<AppRule>,
}

impl Default for PauseConfig {
    /// The spec gives no defaults for the flags: only `fullscreen_pause` is on.
    fn default() -> Self {
        Self {
            strategy: Strategy::Grid,
            arrangement: Arrangement::Per,
            display_pause: DisplayPause::Per,
            tile_size: 50,
            threshold: 0.05,
            battery_pause: false,
            battery_saver_pause: false,
            remote_desktop_pause: false,
            focused_app_pause: false,
            fullscreen_pause: true,
            app_rules: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PauseDecision {
    PauseAll,
    PlayAll,
    /// `true` means pause.
    PerDisplay(HashMap<MonitorId, bool>),
}

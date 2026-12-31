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

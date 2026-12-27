//! Collects a [`Snapshot`] from Windows. The only Win32 code in this crate.
//!
//! The process should be per-monitor DPI aware (see the host's manifest), or
//! window and monitor rectangles may be scaled inconsistently.

use crate::{DisplaySnapshot, NotificationState, Rect, Snapshot, SystemSnapshot, WindowSnapshot};
use std::{ffi::c_void, mem::size_of};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging as wm;

/// Never panics; a failed query leaves the harmless ("do not pause") value.
pub fn collect_snapshot() -> Snapshot {
    Snapshot {
        displays: displays(),
        windows: windows(),
        system: system(),
    }
}

// SAFETY (all blocks below): these calls accept stale handles and report
// failure, and every pointer passed outlives its call.

fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        w: r.right.saturating_sub(r.left),
        h: r.bottom.saturating_sub(r.top),
    }
}

fn utf16(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn monitor_info(monitor: HMONITOR) -> Option<DisplaySnapshot> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let ptr = std::ptr::from_mut(&mut info).cast::<MONITORINFO>();
    if !unsafe { GetMonitorInfoW(monitor, ptr) }.as_bool() {
        return None;
    }
    Some(DisplaySnapshot {
        id: utf16(&info.szDevice),
        display_rect: rect(info.monitorInfo.rcMonitor),
        working_area: rect(info.monitorInfo.rcWork),
    })
}

unsafe extern "system" fn on_monitor(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the vector owned by `displays`, which is still running.
    let out = unsafe { &mut *(data.0 as *mut Vec<DisplaySnapshot>) };
    out.extend(monitor_info(m));
    TRUE
}

fn displays() -> Vec<DisplaySnapshot> {
    let mut out: Vec<DisplaySnapshot> = Vec::new();
    let data = LPARAM(std::ptr::from_mut(&mut out) as isize);
    if !unsafe { EnumDisplayMonitors(None, None, Some(on_monitor), data) }.as_bool() {
        tracing::warn!("EnumDisplayMonitors failed");
    }
    out
}

unsafe extern "system" fn on_window(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the vector owned by `windows`, which is still running.
    let out = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
    out.push(hwnd);
    TRUE
}

fn windows() -> Vec<WindowSnapshot> {
    let mut handles: Vec<HWND> = Vec::new();
    let data = LPARAM(std::ptr::from_mut(&mut handles) as isize);
    if let Err(error) = unsafe { wm::EnumWindows(Some(on_window), data) } {
        tracing::warn!(%error, "EnumWindows failed");
    }
    handles.into_iter().map(window).collect()
}

fn window(hwnd: HWND) -> WindowSnapshot {
    let visible = unsafe { wm::IsWindowVisible(hwnd) }.as_bool();
    let mut cloaked = 0u32;
    // On failure `cloaked` stays 0.
    let _ = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            std::ptr::from_mut(&mut cloaked).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    };
    let ex = unsafe { wm::GetWindowLongW(hwnd, wm::GWL_EXSTYLE) } as u32;
    let has = |style: wm::WINDOW_EX_STYLE| ex & style.0 != 0;

    let mut bounds = RECT::default();
    let valid = unsafe { wm::GetWindowRect(hwnd, &mut bounds) }.is_ok()
        && bounds.right > bounds.left
        && bounds.bottom > bounds.top;

    let unowned =
        unsafe { wm::GetWindow(hwnd, wm::GW_OWNER) }.map_or(true, |owner| owner.0.is_null());
    let is_root = unsafe { wm::GetAncestor(hwnd, wm::GA_ROOT) } == hwnd;
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };

    WindowSnapshot {
        hwnd: hwnd.0 as u64,
        rect: rect(bounds),
        monitor: monitor_info(monitor).map(|d| d.id).unwrap_or_default(),
        is_visible: visible,
        is_cloaked: cloaked != 0,
        is_layered: has(wm::WS_EX_LAYERED),
        is_minimized: unsafe { wm::IsIconic(hwnd) }.as_bool(),
        is_tool_window: has(wm::WS_EX_TOOLWINDOW),
        is_noactivate: has(wm::WS_EX_NOACTIVATE),
        is_appwindow: has(wm::WS_EX_APPWINDOW),
        has_valid_rect: valid,
        has_title: unsafe { wm::GetWindowTextLengthW(hwnd) } > 0,
        is_top_level: unowned && is_root,
        is_maximized: unsafe { wm::IsZoomed(hwnd) }.as_bool(),
        // Invisible windows are never eligible, so skip opening their process.
        process_name: if visible && cloaked == 0 {
            process_name(hwnd).unwrap_or_default()
        } else {
            String::new()
        },
    }
}

fn process_name(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe { wm::GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    queried.ok()?;
    let path = utf16(&buf);
    path.rsplit('\\').next().map(str::to_owned)
}

fn system() -> SystemSnapshot {
    let foreground = Some(unsafe { wm::GetForegroundWindow() }).filter(|h| !h.0.is_null());

    let mut power = SYSTEM_POWER_STATUS::default();
    let power = unsafe { GetSystemPowerStatus(&mut power) }
        .is_ok()
        .then_some(power);

    let notification_state = unsafe { SHQueryUserNotificationState() }.ok().map(|state| {
        if state == QUNS_RUNNING_D3D_FULL_SCREEN {
            NotificationState::RunningD3dFullScreen
        } else {
            NotificationState::Other
        }
    });

    SystemSnapshot {
        foreground_hwnd: foreground.map(|h| h.0 as u64),
        foreground_process: foreground.and_then(process_name),
        ac_online: power.is_none_or(|p| p.ACLineStatus != 0),
        battery_saver_on: power.is_some_and(|p| p.SystemStatusFlag == 1),
        // Polled. Lively tracks session transitions as events instead.
        is_remote_session: unsafe { wm::GetSystemMetrics(wm::SM_REMOTESESSION) } != 0,
        notification_state,
    }
}

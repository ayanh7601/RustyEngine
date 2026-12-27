//! The only place Win32 is touched. Everything else takes `Win32Ops`.

use crate::backend::Hwnd;
use std::time::Duration;

pub const GWL_STYLE: i32 = -16;
pub const GWL_EXSTYLE: i32 = -20;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
pub const WS_EX_NOREDIRECTIONBITMAP: u32 = 0x0020_0000;
pub const LWA_ALPHA: u32 = 0x2;
pub const SWP_NOSIZE: u32 = 0x0001;
pub const SWP_NOMOVE: u32 = 0x0002;
pub const SWP_NOACTIVATE: u32 = 0x0010;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HwndInsertAfter {
    Window(Hwnd),
    Bottom,
}

/// Seam over user32. `None` / `false` mean the call failed.
pub trait Win32Ops {
    fn find_progman(&self) -> Option<Hwnd>;
    fn send_message_timeout(&self, hwnd: Hwnd, msg: u32, w: usize, l: isize, timeout_ms: u32);
    fn enum_top_level_windows(&self) -> Vec<Hwnd>;
    fn find_window_ex(
        &self,
        parent: Option<Hwnd>,
        after: Option<Hwnd>,
        class: &str,
        title: Option<&str>,
    ) -> Option<Hwnd>;
    /// All descendants, in `EnumChildWindows` order.
    fn enum_child_windows(&self, parent: Hwnd) -> Vec<Hwnd>;
    /// Previous parent, or `None` when SetParent returned NULL.
    fn set_parent(&self, child: Hwnd, parent: Hwnd) -> Option<Hwnd>;
    #[allow(clippy::too_many_arguments)]
    fn set_window_pos(
        &self,
        hwnd: Hwnd,
        after: HwndInsertAfter,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> bool;
    fn set_window_long(&self, hwnd: Hwnd, index: i32, value: i32) -> Option<i32>;
    fn get_window_long(&self, hwnd: Hwnd, index: i32) -> Option<i32>;
    fn set_layered_window_attributes(&self, hwnd: Hwnd, cr_key: u32, alpha: u8, flags: u32)
        -> bool;
    fn get_explorer_pid(&self) -> Option<u32>;
    fn sleep(&self, duration: Duration);

    fn get_extended_style(&self, hwnd: Hwnd) -> Option<u32> {
        self.get_window_long(hwnd, GWL_EXSTYLE).map(|v| v as u32)
    }
}

#[cfg(windows)]
pub use real::RealWin32;

#[cfg(windows)]
mod real {
    use super::{HwndInsertAfter, Win32Ops};
    use crate::backend::Hwnd;
    use ::windows::core::PCWSTR;
    use ::windows::Win32::Foundation::{
        GetLastError, SetLastError, BOOL, COLORREF, HWND, LPARAM, TRUE, WIN32_ERROR, WPARAM,
    };
    use ::windows::Win32::UI::WindowsAndMessaging as wm;
    use std::{ffi::c_void, time::Duration};

    /// Production implementation. Call from the thread that owns the surfaces.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct RealWin32;

    impl RealWin32 {
        /// Message id the host's window procedure should watch for; on receipt
        /// call `ExplorerPidTracker::on_taskbar_created`. `None` on failure.
        pub fn taskbar_created_message(&self) -> Option<u32> {
            let name = wide("TaskbarCreated");
            // SAFETY: `name` is NUL-terminated and outlives the call.
            let id = unsafe { wm::RegisterWindowMessageW(PCWSTR(name.as_ptr())) };
            (id != 0).then_some(id)
        }
    }

    fn raw(h: Hwnd) -> HWND {
        HWND(h.0 as *mut c_void)
    }

    fn wrap(h: HWND) -> Option<Hwnd> {
        (!h.0.is_null()).then_some(Hwnd(h.0 as isize))
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `&mut Vec<Hwnd>` passed by the enumerating
        // caller, which is blocked until enumeration ends.
        let out = unsafe { &mut *(data.0 as *mut Vec<Hwnd>) };
        out.push(Hwnd(hwnd.0 as isize));
        TRUE
    }

    // SAFETY (all blocks below): these user32 calls accept stale or invalid
    // handles and report failure; pointers passed live for the whole call.
    impl Win32Ops for RealWin32 {
        fn find_progman(&self) -> Option<Hwnd> {
            let class = wide("Progman");
            unsafe { wm::FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }
                .ok()
                .and_then(wrap)
        }

        fn send_message_timeout(&self, hwnd: Hwnd, msg: u32, w: usize, l: isize, timeout_ms: u32) {
            // Lively ignores the result (WinDesktopCore.cs:177-217).
            unsafe {
                wm::SendMessageTimeoutW(
                    raw(hwnd),
                    msg,
                    WPARAM(w),
                    LPARAM(l),
                    wm::SMTO_NORMAL,
                    timeout_ms,
                    None,
                );
            }
        }

        fn enum_top_level_windows(&self) -> Vec<Hwnd> {
            let mut out: Vec<Hwnd> = Vec::new();
            let data = LPARAM(&mut out as *mut _ as isize);
            if let Err(error) = unsafe { wm::EnumWindows(Some(collect), data) } {
                tracing::warn!(%error, "EnumWindows failed");
            }
            out
        }

        fn find_window_ex(
            &self,
            parent: Option<Hwnd>,
            after: Option<Hwnd>,
            class: &str,
            title: Option<&str>,
        ) -> Option<Hwnd> {
            let class = wide(class);
            let title = title.map(wide);
            let title_ptr = title
                .as_ref()
                .map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr()));
            unsafe {
                wm::FindWindowExW(
                    raw(parent.unwrap_or_default()),
                    raw(after.unwrap_or_default()),
                    PCWSTR(class.as_ptr()),
                    title_ptr,
                )
            }
            .ok()
            .and_then(wrap)
        }

        fn enum_child_windows(&self, parent: Hwnd) -> Vec<Hwnd> {
            let mut out: Vec<Hwnd> = Vec::new();
            let data = LPARAM(&mut out as *mut _ as isize);
            // The return value of EnumChildWindows is documented as unused.
            let _ = unsafe { wm::EnumChildWindows(raw(parent), Some(collect), data) };
            out
        }

        fn set_parent(&self, child: Hwnd, parent: Hwnd) -> Option<Hwnd> {
            unsafe { wm::SetParent(raw(child), raw(parent)) }
                .ok()
                .and_then(wrap)
        }

        fn set_window_pos(
            &self,
            hwnd: Hwnd,
            after: HwndInsertAfter,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> bool {
            let after = match after {
                HwndInsertAfter::Window(h) => raw(h),
                HwndInsertAfter::Bottom => wm::HWND_BOTTOM,
            };
            let flags = wm::SET_WINDOW_POS_FLAGS(flags);
            unsafe { wm::SetWindowPos(raw(hwnd), after, x, y, cx, cy, flags) }.is_ok()
        }

        fn set_window_long(&self, hwnd: Hwnd, index: i32, value: i32) -> Option<i32> {
            // Zero is a valid previous value, so consult the last-error code.
            unsafe {
                SetLastError(WIN32_ERROR(0));
                let previous =
                    wm::SetWindowLongW(raw(hwnd), wm::WINDOW_LONG_PTR_INDEX(index), value);
                (previous != 0 || GetLastError() == WIN32_ERROR(0)).then_some(previous)
            }
        }

        fn get_window_long(&self, hwnd: Hwnd, index: i32) -> Option<i32> {
            unsafe {
                SetLastError(WIN32_ERROR(0));
                let value = wm::GetWindowLongW(raw(hwnd), wm::WINDOW_LONG_PTR_INDEX(index));
                (value != 0 || GetLastError() == WIN32_ERROR(0)).then_some(value)
            }
        }

        fn set_layered_window_attributes(
            &self,
            hwnd: Hwnd,
            cr_key: u32,
            alpha: u8,
            flags: u32,
        ) -> bool {
            unsafe {
                wm::SetLayeredWindowAttributes(
                    raw(hwnd),
                    COLORREF(cr_key),
                    alpha,
                    wm::LAYERED_WINDOW_ATTRIBUTES_FLAGS(flags),
                )
            }
            .is_ok()
        }

        fn get_explorer_pid(&self) -> Option<u32> {
            // The taskbar window is owned by the shell's Explorer process.
            let class = wide("Shell_TrayWnd");
            let tray = unsafe { wm::FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }.ok()?;
            let mut pid = 0u32;
            unsafe { wm::GetWindowThreadProcessId(tray, Some(&mut pid)) };
            (pid != 0).then_some(pid)
        }

        fn sleep(&self, duration: Duration) {
            std::thread::sleep(duration);
        }
    }
}

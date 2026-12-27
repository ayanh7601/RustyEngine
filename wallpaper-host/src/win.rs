//! Window creation, placement, message pump and GDI painting.

use crate::logic::{self, Args};
use std::time::{Duration, Instant};
use wallpaper_backend::backend::windows::{RealWin32, WindowsBackend};
use wallpaper_backend::backend::{AttachOutcome, Hwnd, SurfaceHandle};
use wallpaper_pause::{adapter, evaluate, PauseConfig, Snapshot};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, GetDC, GetMonitorInfoW, MonitorFromPoint, ReleaseDC,
    MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging as wm;

const FRAME: Duration = Duration::from_millis(16);
const EVALUATE_EVERY: Duration = Duration::from_millis(250);
const CLASS: PCWSTR = w!("RustyEngineWallpaper");

// SAFETY (all blocks below): handles are owned by this thread or checked by the
// callee, and every pointer passed outlives its call.

/// Surface types must be usable from the thread that owns them; record that
/// they are also `Send + Sync`, so the compiler will not enforce affinity.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<WindowsBackend<RealWin32>>();
    assert_send_sync::<SurfaceHandle>();
};

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        // The render loop owns every pixel.
        wm::WM_ERASEBKGND => LRESULT(1),
        wm::WM_DESTROY => {
            unsafe { wm::PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { wm::DefWindowProcW(hwnd, msg, w, l) },
    }
}

/// Destroys the window on every exit path.
struct Window(HWND);

impl Window {
    /// Hidden until attached. A tool window, so the evaluator ignores it even
    /// if it is still top-level.
    fn create() -> Result<Self, String> {
        let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
        let class = wm::WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if unsafe { wm::RegisterClassW(&class) } == 0 {
            return Err("RegisterClassW failed".into());
        }
        let hwnd = unsafe {
            wm::CreateWindowExW(
                wm::WS_EX_TOOLWINDOW | wm::WS_EX_NOACTIVATE,
                CLASS,
                w!("RustyEngine wallpaper"),
                wm::WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                instance,
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;
        Ok(Self(hwnd))
    }

    fn exists(&self) -> bool {
        unsafe { wm::IsWindow(self.0) }.as_bool()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if self.exists() {
            let _ = unsafe { wm::DestroyWindow(self.0) };
        }
    }
}

/// Device name and bounds of the primary display.
fn primary_display() -> Result<(String, RECT), String> {
    let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ptr = std::ptr::from_mut(&mut info).cast::<MONITORINFO>();
    if !unsafe { GetMonitorInfoW(monitor, ptr) }.as_bool() {
        return Err("GetMonitorInfoW failed".into());
    }
    let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(0);
    let id = String::from_utf16_lossy(&info.szDevice[..len]);
    Ok((id, info.monitorInfo.rcMonitor))
}

/// Cover `bounds`. The parent spans the virtual screen, so coordinates are
/// relative to the virtual origin (WinDesktopCore.cs:765-813).
fn place(window: &Window, bounds: RECT) -> Result<(i32, i32), String> {
    let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    let origin_x = unsafe { wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN) };
    let origin_y = unsafe { wm::GetSystemMetrics(wm::SM_YVIRTUALSCREEN) };
    unsafe {
        wm::SetWindowPos(
            window.0,
            None,
            bounds.left - origin_x,
            bounds.top - origin_y,
            width,
            height,
            wm::SWP_NOACTIVATE | wm::SWP_NOZORDER,
        )
    }
    .map_err(|e| format!("SetWindowPos failed: {e}"))?;
    let _ = unsafe { wm::ShowWindow(window.0, wm::SW_SHOWNA) };
    Ok((width, height))
}

/// Returns false once WM_QUIT arrives.
fn pump_messages() -> bool {
    let mut msg = wm::MSG::default();
    while unsafe { wm::PeekMessageW(&mut msg, None, 0, 0, wm::PM_REMOVE) }.as_bool() {
        if msg.message == wm::WM_QUIT {
            return false;
        }
        unsafe { wm::DispatchMessageW(&msg) };
    }
    true
}

fn fill(window: &Window, (width, height): (i32, i32), (r, g, b): (u8, u8, u8)) -> bool {
    let area = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    unsafe {
        let dc = GetDC(window.0);
        if dc.is_invalid() {
            return false;
        }
        // COLORREF is 0x00BBGGRR.
        let color = u32::from_le_bytes([r, g, b, 0]);
        let brush = CreateSolidBrush(COLORREF(color));
        let filled = FillRect(dc, &area, brush) != 0;
        let _ = DeleteObject(brush);
        ReleaseDC(window.0, dc);
        filled
    }
}

/// What might have caused a pause, for `--debug`.
fn log_candidates(snapshot: &Snapshot, display: &str) {
    let candidates = snapshot.windows.iter().filter(|w| {
        w.monitor == display && w.is_visible && !w.is_cloaked && !w.is_layered && !w.is_tool_window
    });
    for w in candidates {
        tracing::debug!(
            process = %w.process_name,
            hwnd = w.hwnd,
            rect = ?w.rect,
            maximized = w.is_maximized,
            "window on display"
        );
    }
}

pub fn run(args: &Args) -> Result<(), String> {
    let started = Instant::now();
    let window = Window::create()?;

    let backend = WindowsBackend::new(RealWin32);
    let surface = SurfaceHandle::from_raw(Hwnd(window.0 .0 as isize));
    let (outcome, error) = backend.attach_to_current_shell(&surface);
    tracing::info!("attach outcome: {outcome:?}");
    match outcome {
        AttachOutcome::Attached | AttachOutcome::AttachedButZOrderWrong => {}
        AttachOutcome::AttachedButZOrderUnrepaired => {
            tracing::warn!("desktop icons may be hidden: z-order not repaired");
        }
        AttachOutcome::AttachFailed | AttachOutcome::DiscoveryFailed => {
            return Err(match error {
                Some(error) => format!("could not attach: {error}"),
                None => "could not attach".into(),
            });
        }
    }

    let (monitor, bounds) = primary_display()?;
    let size = place(&window, bounds)?;

    let config = PauseConfig {
        battery_pause: true,
        ..PauseConfig::default()
    };
    let mut paused = None;
    let mut last_eval: Option<Instant> = None;
    let mut frames = 0u64;

    while pump_messages() {
        if args.run_for.is_some_and(|limit| started.elapsed() >= limit) {
            break;
        }
        if last_eval.is_none_or(|at| at.elapsed() >= EVALUATE_EVERY) {
            let snapshot = adapter::collect_snapshot();
            let decision = evaluate(&snapshot, &config);
            let now = logic::is_paused(&decision, &monitor);
            if paused != Some(now) {
                tracing::info!("pause decision: paused={now} display={monitor}");
                log_candidates(&snapshot, &monitor);
                if now {
                    fill(&window, size, (0, 0, 0));
                }
                paused = Some(now);
            }
            last_eval = Some(Instant::now());
        }
        if paused != Some(true) && fill(&window, size, logic::color(frames)) {
            frames += 1;
        }
        std::thread::sleep(FRAME);
    }

    // Explorer destroys child windows when it restarts. Recovery is not wired yet.
    if !window.exists() {
        return Err("wallpaper window was destroyed externally".into());
    }
    tracing::info!("exiting after painting {frames} frames");
    Ok(())
}

//! Window creation, placement, message pump, render loop and GDI fallback.

use crate::logic::{self, Args};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use wallpaper_backend::backend::windows::{RealWin32, WindowsBackend};
use wallpaper_backend::backend::{
    AttachOutcome, DesktopBackend, Hwnd, Layout, ShellTree, SurfaceHandle,
};
use wallpaper_pause::{adapter, evaluate, Snapshot};
use wallpaper_video::{GpuVideo, MediaDecoder, MediaFrame};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetDC, GetMonitorInfoW, MonitorFromPoint, ReleaseDC, StretchDIBits, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, MONITORINFO, MONITORINFOEXW,
    MONITOR_DEFAULTTOPRIMARY, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging as wm;

const FRAME: Duration = Duration::from_millis(16);
const CLASS: PCWSTR = w!("RustyEngineWallpaper");
pub(crate) const WM_APP_PAUSE: u32 = wm::WM_APP + 1;
pub(crate) const WM_APP_RESUME: u32 = wm::WM_APP + 2;
pub(crate) const WM_APP_QUIT: u32 = wm::WM_APP + 3;
static MANUAL_PAUSE: AtomicBool = AtomicBool::new(false);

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
        WM_APP_PAUSE => {
            MANUAL_PAUSE.store(true, Ordering::Relaxed);
            LRESULT(0)
        }
        WM_APP_RESUME => {
            MANUAL_PAUSE.store(false, Ordering::Relaxed);
            LRESULT(0)
        }
        WM_APP_QUIT => {
            unsafe { wm::PostQuitMessage(0) };
            LRESULT(0)
        }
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
    /// Visible from creation. A tool window, so the evaluator ignores it even
    /// if it is still top-level.
    fn create(layered: bool) -> Result<Self, String> {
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
                wm::WS_EX_TOOLWINDOW
                    | wm::WS_EX_NOACTIVATE
                    | if layered {
                        wm::WS_EX_LAYERED
                    } else {
                        wm::WINDOW_EX_STYLE::default()
                    },
                CLASS,
                w!("RustyEngine wallpaper"),
                wm::WS_POPUP | wm::WS_VISIBLE,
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
        let window = Self(hwnd);
        if layered {
            unsafe { wm::SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, wm::LWA_ALPHA) }
                .map_err(|e| format!("SetLayeredWindowAttributes failed: {e}"))?;
        }
        Ok(window)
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
    Ok((width, height))
}

/// Logs Progman's direct children from top to bottom after the host window is
/// positioned and shown. `GW_HWNDPREV` and `GW_HWNDNEXT` expose each sibling's
/// immediate neighbors in the same Z-order.
fn log_progman_z_order(shell: &ShellTree, wallpaper: Hwnd) {
    if shell.layout != Layout::Raised || shell.is_worker_w_parent {
        return;
    }

    let progman = HWND(shell.progman.0 as *mut _);
    let mut child = unsafe { wm::GetWindow(progman, wm::GW_CHILD) }.unwrap_or_default();
    let mut index = 0usize;
    while !child.0.is_null() {
        let handle = Hwnd(child.0 as isize);
        let previous = unsafe { wm::GetWindow(child, wm::GW_HWNDPREV) }.unwrap_or_default();
        let next = unsafe { wm::GetWindow(child, wm::GW_HWNDNEXT) }.unwrap_or_default();
        let role = if handle == shell.def_view {
            "def_view"
        } else if handle == wallpaper {
            "wallpaper"
        } else if handle == shell.worker_w {
            "worker_w"
        } else {
            "other"
        };
        tracing::info!(
            "progman child z-order: index={index} role={role} hwnd={:#x} prev={:#x} next={:#x}",
            child.0 as usize,
            previous.0 as usize,
            next.0 as usize,
        );
        child = next;
        index += 1;
    }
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

fn paint_media(window: &Window, frame: &MediaFrame) -> bool {
    let (width, height) = client_size(window.0);
    if width == 0 || height == 0 || frame.width == 0 || frame.height == 0 {
        return false;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: frame.width as i32,
            biHeight: -(frame.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: frame.bgra.len().min(u32::MAX as usize) as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let dc = GetDC(window.0);
        if dc.is_invalid() {
            return false;
        }
        let result = StretchDIBits(
            dc,
            0,
            0,
            width as i32,
            height as i32,
            0,
            0,
            frame.width as i32,
            frame.height as i32,
            Some(frame.bgra.as_ptr().cast()),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        ReleaseDC(window.0, dc);
        result != 0 && result != -1
    }
}

/// Width and height of the window's client area.
pub fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut area = RECT::default();
    if unsafe { wm::GetClientRect(hwnd, &mut area) }.is_err() {
        return (0, 0);
    }
    (area.right.max(0) as u32, area.bottom.max(0) as u32)
}

/// GPU playback for video files, using the adapter selected by Windows.
fn start_gpu_video(window: &Window, path: &std::path::Path) -> Option<GpuVideo> {
    if !is_video_path(path) {
        return None;
    }
    let (width, height) = client_size(window.0);
    match wallpaper_video::open_gpu_video(window.0 .0 as isize, path, width, height) {
        Ok(video) => Some(video),
        Err(error) => {
            tracing::warn!("GPU video unavailable: {error}; using the CPU");
            None
        }
    }
}

fn open_media(path: &std::path::Path) -> Result<MediaDecoder, String> {
    wallpaper_video::open_media_decoder(path)
        .map_err(|error| format!("could not decode media: {error}"))
}

fn start_playback(
    window: &Window,
    path: &std::path::Path,
    hardware_acceleration: bool,
) -> Result<(Option<GpuVideo>, Option<MediaDecoder>), String> {
    let gpu = if hardware_acceleration {
        start_gpu_video(window, path)
    } else {
        None
    };
    if gpu.is_some() {
        tracing::info!("video host: using GPU pipeline");
        Ok((gpu, None))
    } else {
        tracing::info!("video host: using CPU fallback");
        Ok((None, Some(open_media(path)?)))
    }
}

fn is_video_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["mp4", "m4v", "mov", "avi", "wmv", "mkv", "webm"]
                .iter()
                .any(|video_extension| extension.eq_ignore_ascii_case(video_extension))
        })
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
    let loaded = logic::load_pause_config(args)?;
    let hardware_acceleration = loaded.hardware_acceleration;
    let config = loaded.config;
    let pause_enabled = loaded.enabled;
    let evaluate_every = loaded.poll_interval;
    tracing::info!(strategy = ?config.strategy, enabled = pause_enabled, "pause configuration loaded");
    let window = Window::create(true)?;

    let backend = WindowsBackend::new(RealWin32);
    let surface = SurfaceHandle::from_raw(Hwnd(window.0 .0 as isize));
    let shell = backend.discover_shell().map_err(|error| {
        tracing::warn!(%error, "cannot attach wallpaper");
        format!("could not attach: {error}")
    })?;
    let outcome = backend.attach(&surface, &shell);
    tracing::info!("attach outcome: {outcome:?}");
    match outcome {
        AttachOutcome::Attached | AttachOutcome::AttachedButZOrderWrong => {}
        AttachOutcome::AttachedButZOrderUnrepaired => {
            tracing::warn!("desktop icons may be hidden: z-order not repaired");
        }
        AttachOutcome::AttachFailed | AttachOutcome::DiscoveryFailed => {
            return Err("could not attach".into());
        }
    }

    let (monitor, bounds) = primary_display()?;
    place(&window, bounds)?;
    log_progman_z_order(&shell, surface.hwnd());
    let path = args
        .media
        .as_deref()
        .ok_or("wallpaper-host needs --media <file>")?;
    let (mut gpu, mut media) = start_playback(&window, path, hardware_acceleration)?;
    let mut paused = None;
    let mut last_eval: Option<Instant> = None;
    let mut was_manual_paused = false;
    let mut playback_released = false;
    let mut paused_frame: Option<MediaFrame> = None;
    let mut frames = 0u64;
    let started = Instant::now();

    while pump_messages() {
        if args.run_for.is_some_and(|limit| started.elapsed() >= limit) {
            break;
        }
        let manual_pause = MANUAL_PAUSE.load(Ordering::Relaxed);
        if manual_pause {
            paused = Some(true);
        } else if was_manual_paused {
            last_eval = None;
        }
        was_manual_paused = manual_pause;
        let frame_start = Instant::now();
        if last_eval.is_none_or(|at| at.elapsed() >= evaluate_every) {
            let app_snapshot = adapter::collect_snapshot();
            let now = if pause_enabled {
                let decision = evaluate(&app_snapshot, &config);
                logic::is_paused(&decision, &monitor)
            } else {
                false
            } || MANUAL_PAUSE.load(Ordering::Relaxed);
            if paused != Some(now) {
                tracing::info!("pause decision: paused={now} display={monitor}");
                log_candidates(&app_snapshot, &monitor);
                paused = Some(now);
            }
            last_eval = Some(Instant::now());
        }

        if paused == Some(true) && !playback_released {
            let snapshot = gpu
                .as_ref()
                .and_then(|video| match video.snapshot_last_frame() {
                    Ok(bytes) => Some(MediaFrame {
                        width: video.size().0,
                        height: video.size().1,
                        bgra: bytes,
                    }),
                    Err(error) => {
                        tracing::warn!(%error, "gpu video: couldn't save paused frame");
                        None
                    }
                });
            gpu = None;
            media = None;
            if let Some(frame) = snapshot {
                let bytes = frame.bgra.len();
                if !paint_media(&window, &frame) {
                    return Err("could not paint paused video snapshot".into());
                }
                tracing::info!(
                    "gpu video: paused, snapshot saved ({bytes} bytes), resources released"
                );
                paused_frame = Some(frame);
            } else {
                paused_frame = None;
                tracing::info!("video host: playback resources released while paused");
            }
            playback_released = true;
        } else if paused == Some(false) && playback_released {
            let resume_started = Instant::now();
            (gpu, media) = start_playback(&window, path, hardware_acceleration)?;
            if gpu.is_some() {
                tracing::info!(
                    "gpu video: resumed, first frame in {} ms",
                    resume_started.elapsed().as_millis()
                );
            }
            paused_frame = None;
            playback_released = false;
        }

        if paused != Some(true) {
            if let Some(video) = gpu.as_mut() {
                match video.present_next() {
                    Ok(presented) => frames += u64::from(presented),
                    Err(error) => {
                        tracing::warn!("GPU video failed: {error}; using the CPU");
                        gpu = None;
                        media = Some(open_media(path)?);
                        tracing::info!("video host: using CPU fallback");
                    }
                }
            } else if let Some(decoder) = media.as_mut() {
                match decoder.next_frame() {
                    Ok(Some(frame)) => {
                        if !paint_media(&window, &frame) {
                            return Err("could not paint decoded media frame".into());
                        }
                        frames += 1;
                    }
                    Ok(None) => {}
                    Err(error) => return Err(format!("media playback failed: {error}")),
                }
            }
        }

        let due = gpu
            .as_ref()
            .map(GpuVideo::until_due)
            .or_else(|| media.as_ref().map(MediaDecoder::until_due));
        let wait = match due {
            Some(due) if paused != Some(true) => due.min(FRAME),
            _ => FRAME.saturating_sub(frame_start.elapsed()),
        };
        std::thread::sleep(wait);
    }

    if !window.exists() {
        return Err("wallpaper window was destroyed externally".into());
    }
    let painter = if gpu.is_some() { "D3D11 video" } else { "GDI" };
    tracing::info!("exiting after painting {frames} frames ({painter})");
    drop(paused_frame);
    Ok(())
}

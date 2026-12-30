//! Window creation, placement, message pump, render loop and GDI fallback.

use crate::logic::{self, Args};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use wallpaper_backend::backend::windows::{RealWin32, WindowsBackend};
use wallpaper_backend::backend::{
    AttachOutcome, DesktopBackend, Hwnd, Layout, ShellTree, SurfaceHandle,
};
use wallpaper_pause::{adapter, evaluate, Snapshot};
use wallpaper_render::{
    builtin_gradient, load_scene_package, GpuVideo, MediaDecoder, MediaFrame, RenderError, Renderer,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, GetDC, GetMonitorInfoW, MonitorFromPoint, ReleaseDC,
    StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging as wm;

const FRAME: Duration = Duration::from_millis(16);
/// Consecutive failed frames (about a second) before giving up on wgpu.
const MAX_RENDER_FAILURES: u32 = 60;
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

fn open_media(path: &std::path::Path) -> Result<MediaDecoder, String> {
    MediaDecoder::open(path).map_err(|error| format!("could not decode media: {error}"))
}

/// GPU playback for video files, using the adapter selected by Windows.
fn start_gpu_video(window: &Window, path: &std::path::Path) -> Option<GpuVideo> {
    if !is_video_path(path) {
        return None;
    }
    match GpuVideo::open(window.0 .0 as isize, path) {
        Ok(video) => {
            tracing::info!("video path: D3D11 (GPU)");
            Some(video)
        }
        Err(error) => {
            tracing::warn!("GPU video unavailable: {error}; using the CPU");
            None
        }
    }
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
    let media = if gpu.is_none() {
        if is_video_path(path) {
            if hardware_acceleration {
                tracing::info!("video path: CPU MediaDecoder fallback");
            } else {
                tracing::info!("video path: CPU MediaDecoder (hardware acceleration disabled)");
            }
        } else {
            tracing::info!("media path: CPU MediaDecoder");
        }
        Some(open_media(path)?)
    } else {
        None
    };
    Ok((gpu, media))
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

fn start_renderer(args: &Args, window: &Window) -> Option<Renderer> {
    if args.no_wgpu {
        tracing::info!("painting with GDI fallback (--no-wgpu)");
        return None;
    }
    let scene = match args.scene.as_deref() {
        Some(path) => match load_scene_package(path) {
            Ok(scene) => {
                tracing::info!(
                    "scene loaded: name={} speed={} hue={}",
                    scene.name,
                    scene.speed,
                    scene.hue
                );
                scene
            }
            Err(error) => {
                tracing::warn!("scene load failed: {error}; using built-in gradient");
                builtin_gradient()
            }
        },
        None => builtin_gradient(),
    };
    let (width, height) = client_size(window.0);
    match Renderer::new(Hwnd(window.0 .0 as isize), width, height, &scene) {
        Ok(renderer) => {
            let format = renderer.format();
            tracing::info!("wgpu surface configured: {format:?} {width}x{height}");
            Some(renderer)
        }
        Err(err) => {
            tracing::warn!("wgpu surface creation failed: {err}; falling back to GDI");
            tracing::info!("painting with GDI fallback");
            None
        }
    }
}

/// Render one frame, reconfiguring and retrying once if the surface is stale.
fn render(renderer: &mut Renderer) -> Result<(), RenderError> {
    match renderer.render_frame() {
        Err(RenderError::SurfaceLost | RenderError::SurfaceOutdated) => {
            renderer.reconfigure()?;
            renderer.render_frame()
        }
        other => other,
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
    let loaded = logic::load_pause_config(args)?;
    let hardware_acceleration = loaded.hardware_acceleration;
    let config = loaded.config;
    let pause_enabled = loaded.enabled;
    let evaluate_every = loaded.poll_interval;
    tracing::info!(strategy = ?config.strategy, enabled = pause_enabled, "pause configuration loaded");
    // On the raised desktop (Windows 11 24H2+), GDI painting only shows in a
    // layered child. Media is always painted with GDI.
    let window = Window::create(args.media.is_some() || args.no_wgpu)?;

    let backend = WindowsBackend::new(RealWin32);
    let surface = SurfaceHandle::from_raw(Hwnd(window.0 .0 as isize));
    let shell = match backend.discover_shell() {
        Ok(shell) => shell,
        Err(error) => {
            tracing::warn!(%error, "cannot attach wallpaper");
            return Err(format!("could not attach: {error}"));
        }
    };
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
    let size = place(&window, bounds)?;
    log_progman_z_order(&shell, surface.hwnd());
    let (mut gpu, mut media) = match args.media.as_deref() {
        Some(path) => start_playback(&window, path, hardware_acceleration)?,
        None => (None, None),
    };
    // Declared after `window`, so it is dropped before the window is destroyed.
    let mut renderer = if args.media.is_none() {
        start_renderer(args, &window)
    } else {
        None
    };
    let mut failures = 0u32;

    let mut paused = None;
    let mut last_eval: Option<Instant> = None;
    let mut was_manual_paused = false;
    let mut playback_released = false;
    let mut frames = 0u64;

    // Time the run from here, so slow start-up (first wgpu init) does not use it up.
    let started = Instant::now();
    while pump_messages() {
        if args.run_for.is_some_and(|limit| started.elapsed() >= limit) {
            break;
        }
        let manual_pause = MANUAL_PAUSE.load(Ordering::Relaxed);
        if manual_pause {
            paused = Some(true);
        } else if was_manual_paused {
            // Re-evaluate immediately after a user resume.
            last_eval = None;
        }
        was_manual_paused = manual_pause;
        let frame_start = Instant::now();
        if last_eval.is_none_or(|at| at.elapsed() >= evaluate_every) {
            let snapshot = adapter::collect_snapshot();
            let now = if pause_enabled {
                let decision = evaluate(&snapshot, &config);
                logic::is_paused(&decision, &monitor)
            } else {
                false
            } || MANUAL_PAUSE.load(Ordering::Relaxed);
            if paused != Some(now) {
                tracing::info!("pause decision: paused={now} display={monitor}");
                log_candidates(&snapshot, &monitor);
                paused = Some(now);
            }
            if let Some(renderer) = renderer.as_mut() {
                let (width, height) = client_size(window.0);
                if width > 0 && height > 0 && renderer.size() != (width, height) {
                    renderer.resize(width, height);
                }
            }
            last_eval = Some(Instant::now());
        }
        if paused == Some(true) && !playback_released {
            // Keep the displayed frame, but release Media Foundation and D3D11
            // objects while playback is paused.
            gpu = None;
            media = None;
            playback_released = true;
        } else if paused == Some(false) && playback_released {
            if let Some(path) = args.media.as_deref() {
                (gpu, media) = start_playback(&window, path, hardware_acceleration)?;
            }
            playback_released = false;
        }
        // While paused the last frame stays on screen.
        if paused != Some(true) {
            if let Some(video) = gpu.as_mut() {
                match video.present_next() {
                    Ok(presented) => frames += u64::from(presented),
                    Err(error) => {
                        tracing::warn!("GPU video failed: {error}; using the CPU");
                        gpu = None;
                        tracing::info!("video path: CPU MediaDecoder fallback");
                        media = args.media.as_deref().map(open_media).transpose()?;
                    }
                }
            } else if let Some(media) = media.as_mut() {
                match media.next_frame() {
                    Ok(Some(frame)) => {
                        if !paint_media(&window, &frame) {
                            return Err("could not paint decoded media frame".into());
                        }
                        frames += 1;
                    }
                    Ok(None) => {}
                    Err(error) => return Err(format!("media playback failed: {error}")),
                }
            } else {
                match renderer.as_mut().map(render) {
                    None => {
                        if fill(&window, size, logic::color(frames)) {
                            frames += 1;
                        }
                    }
                    Some(Ok(())) => {
                        if frames == 0 {
                            tracing::info!("wgpu presented its first frame");
                        }
                        frames += 1;
                        failures = 0;
                    }
                    Some(Err(RenderError::Timeout)) => {}
                    Some(Err(error)) => {
                        if failures == 0 {
                            tracing::warn!("wgpu frame failed: {error}");
                        }
                        failures += 1;
                        if matches!(error, RenderError::DeviceLost)
                            || failures >= MAX_RENDER_FAILURES
                        {
                            tracing::warn!(
                                "giving up on wgpu: {error}; painting with GDI fallback"
                            );
                            renderer = None;
                        }
                    }
                }
            }
        }
        // Vsync may already have used up the frame time. Media wakes when its
        // next frame is due.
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

    // Explorer destroys child windows when it restarts. Recovery is not wired yet.
    if !window.exists() {
        return Err("wallpaper window was destroyed externally".into());
    }
    let painter = match (&gpu, &renderer) {
        (Some(_), _) => "D3D11 video",
        (None, Some(_)) => "wgpu",
        (None, None) => "GDI",
    };
    tracing::info!("exiting after painting {frames} frames ({painter})");
    Ok(())
}

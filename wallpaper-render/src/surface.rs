//! A wgpu surface on a window that someone else created and owns.

use crate::RenderError;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};
use std::num::NonZeroIsize;
use std::panic::{catch_unwind, AssertUnwindSafe};
use wallpaper_backend::backend::Hwnd;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWLP_HINSTANCE};

pub struct RenderSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
}

/// The window must outlive the returned surface.
pub fn create_for_hwnd(
    instance: &wgpu::Instance,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    hwnd: Hwnd,
    width: u32,
    height: u32,
) -> Result<RenderSurface, RenderError> {
    let fail = |reason: String| RenderError::SurfaceCreation { reason };

    let raw = NonZeroIsize::new(hwnd.0).ok_or_else(|| fail("null HWND".into()))?;
    let mut window = Win32WindowHandle::new(raw);
    // DX12 does not need the HINSTANCE, but Vulkan (via WGPU_BACKEND) does.
    // SAFETY: reading a window long from a stale handle just returns zero.
    let instance_handle =
        unsafe { GetWindowLongPtrW(HWND(hwnd.0 as *mut std::ffi::c_void), GWLP_HINSTANCE) };
    window.hinstance = NonZeroIsize::new(instance_handle);

    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: RawDisplayHandle::Windows(WindowsDisplayHandle::new()),
        raw_window_handle: RawWindowHandle::Win32(window),
    };
    // SAFETY: the caller keeps the window alive for as long as the surface.
    let surface = unsafe { instance.create_surface_unsafe(target) }
        .map_err(|error| fail(error.to_string()))?;

    let caps = surface.get_capabilities(adapter);
    // The shader's colors are already display values, so avoid sRGB encoding.
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| !f.is_srgb())
        .or_else(|| caps.formats.first().copied())
        .ok_or_else(|| fail("adapter reports no formats for this window".into()))?;
    let alpha_mode = caps
        .alpha_modes
        .first()
        .copied()
        .unwrap_or(wgpu::CompositeAlphaMode::Auto);

    let mut out = RenderSurface {
        surface,
        config: wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: Vec::new(),
        },
    };
    // This is where DX12 creates the swapchain.
    out.apply(device)?;
    Ok(out)
}

impl RenderSurface {
    /// wgpu 22 panics when `configure` fails, so catch that and return it.
    fn apply(&mut self, device: &wgpu::Device) -> Result<(), RenderError> {
        catch_unwind(AssertUnwindSafe(|| {
            self.surface.configure(device, &self.config)
        }))
        .map_err(|panic| RenderError::SurfaceCreation {
            reason: panic_text(&*panic),
        })
    }

    pub fn reconfigure(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.apply(device)
    }

    pub fn current_format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn surface(&self) -> &wgpu::Surface<'static> {
        &self.surface
    }
}

pub fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "wgpu panicked without a message".into())
}

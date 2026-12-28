//! Instance, adapter and device creation. Needs no window.

use crate::RenderError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// Set by wgpu's device-lost callback.
    pub lost: Arc<AtomicBool>,
    /// Set when wgpu reports an error nothing else handled.
    pub failed: Arc<AtomicBool>,
}

/// DX12 unless `WGPU_BACKEND` overrides it, so results are reproducible.
pub fn create_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::util::backend_bits_from_env().unwrap_or(wgpu::Backends::DX12),
        ..Default::default()
    })
}

pub fn request_gpu(instance: &wgpu::Instance) -> Result<Gpu, RenderError> {
    let request = |power_preference| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference,
            force_fallback_adapter: false,
            compatible_surface: None,
        }))
    };
    let adapter = request(wgpu::PowerPreference::HighPerformance)
        .or_else(|| request(wgpu::PowerPreference::None))
        .ok_or(RenderError::AdapterUnavailable)?;
    let info = adapter.get_info();
    tracing::info!(
        "wgpu adapter: {} ({:?}, {:?})",
        info.name,
        info.backend,
        info.device_type
    );

    let descriptor = wgpu::DeviceDescriptor {
        label: Some("wallpaper"),
        required_features: wgpu::Features::empty(),
        // Allow surfaces as large as the adapter supports.
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
    };
    let (device, queue) =
        pollster::block_on(adapter.request_device(&descriptor, None)).map_err(|error| {
            RenderError::DeviceRequest {
                reason: error.to_string(),
            }
        })?;

    let lost = Arc::new(AtomicBool::new(false));
    let flag = lost.clone();
    device.set_device_lost_callback(move |reason, message| {
        // Also fires on a normal drop, which is not worth an error.
        if !matches!(reason, wgpu::DeviceLostReason::Dropped) {
            tracing::error!("wgpu device lost ({reason:?}): {message}");
            flag.store(true, Ordering::SeqCst);
        }
    });
    // The default handler panics.
    let failed = Arc::new(AtomicBool::new(false));
    let flag = failed.clone();
    device.on_uncaptured_error(Box::new(move |error| {
        tracing::error!("wgpu error: {error}");
        flag.store(true, Ordering::SeqCst);
    }));

    Ok(Gpu {
        adapter,
        device,
        queue,
        lost,
        failed,
    })
}

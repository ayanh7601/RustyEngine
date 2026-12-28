use crate::device::{self, Gpu};
use crate::scene::{SceneError, ScenePackage};
use crate::shader::GradientPipeline;
use crate::surface::{self, RenderSurface};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::time::Instant;
use wallpaper_backend::backend::Hwnd;

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error(transparent)]
    Scene(#[from] SceneError),
    #[error("no suitable GPU adapter")]
    AdapterUnavailable,
    #[error("device request failed: {reason}")]
    DeviceRequest { reason: String },
    /// The exact HRESULT, if any, is in a preceding `wgpu_hal` error log line.
    #[error("{reason}")]
    SurfaceCreation { reason: String },
    #[error("surface lost")]
    SurfaceLost,
    #[error("surface outdated")]
    SurfaceOutdated,
    #[error("timed out waiting for a frame")]
    Timeout,
    #[error("device lost")]
    DeviceLost,
    #[error("frame failed: {reason}")]
    Frame { reason: String },
}

/// Drop this before destroying the window.
pub struct Renderer {
    // Declared first so it is dropped before the device.
    surface: RenderSurface,
    pipeline: GradientPipeline,
    gpu: Gpu,
    start: Instant,
    speed: f32,
    hue: f32,
}

impl Renderer {
    pub fn new(
        hwnd: Hwnd,
        width: u32,
        height: u32,
        scene: &ScenePackage,
    ) -> Result<Self, RenderError> {
        // Any wgpu panic during setup becomes an error, so the host can fall back.
        catch_unwind(|| {
            let instance = device::create_instance();
            let gpu = device::request_gpu(&instance)?;
            let surface = surface::create_for_hwnd(
                &instance,
                &gpu.adapter,
                &gpu.device,
                hwnd,
                width,
                height,
            )?;
            let pipeline =
                GradientPipeline::new(&gpu.device, surface.current_format(), &scene.shader_source)?;
            if gpu.failed.load(Ordering::SeqCst) {
                return Err(RenderError::SurfaceCreation {
                    reason: "wgpu reported an error while building the pipeline".into(),
                });
            }
            Ok(Self {
                surface,
                pipeline,
                gpu,
                start: Instant::now(),
                speed: scene.speed,
                hue: scene.hue,
            })
        })
        .unwrap_or_else(|panic| {
            Err(RenderError::SurfaceCreation {
                reason: surface::panic_text(&*panic),
            })
        })
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.surface.current_format()
    }

    pub fn size(&self) -> (u32, u32) {
        self.surface.size()
    }

    /// A failure is logged here and shows up again on the next frame.
    pub fn resize(&mut self, width: u32, height: u32) {
        if let Err(error) = self.surface.reconfigure(&self.gpu.device, width, height) {
            tracing::warn!("wgpu resize failed: {error}");
        }
    }

    pub fn reconfigure(&mut self) -> Result<(), RenderError> {
        let (width, height) = self.surface.size();
        self.surface.reconfigure(&self.gpu.device, width, height)
    }

    pub fn render_frame(&mut self) -> Result<(), RenderError> {
        if self.gpu.lost.load(Ordering::SeqCst) {
            return Err(RenderError::DeviceLost);
        }
        catch_unwind(AssertUnwindSafe(|| self.draw())).unwrap_or_else(|panic| {
            Err(RenderError::Frame {
                reason: surface::panic_text(&*panic),
            })
        })
    }

    fn draw(&self) -> Result<(), RenderError> {
        let frame = self
            .surface
            .surface()
            .get_current_texture()
            .map_err(|error| match error {
                wgpu::SurfaceError::Lost => RenderError::SurfaceLost,
                wgpu::SurfaceError::Outdated => RenderError::SurfaceOutdated,
                wgpu::SurfaceError::Timeout => RenderError::Timeout,
                wgpu::SurfaceError::OutOfMemory => RenderError::Frame {
                    reason: "out of memory".into(),
                },
            })?;
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.pipeline.update(
            &self.gpu.queue,
            self.start.elapsed().as_secs_f32(),
            self.speed,
            self.hue,
        );
        self.pipeline.render(&mut encoder, &view);
        self.gpu.queue.submit([encoder.finish()]);
        frame.present();
        if self.gpu.failed.swap(false, Ordering::SeqCst) {
            return Err(RenderError::Frame {
                reason: "wgpu reported an error (see log)".into(),
            });
        }
        Ok(())
    }
}

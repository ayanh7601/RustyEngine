//! Renders an animated gradient into an existing window with wgpu (DX12).
//!
//! Everything that touches wgpu or Win32 is Windows-only. Other platforms get
//! just the uniform layout, so the workspace still builds and tests there.

pub mod scene;
mod shader;

pub use scene::{builtin_gradient, load_scene_package, SceneError, ScenePackage};

#[cfg(windows)]
mod device;
#[cfg(windows)]
mod gpu_video;
#[cfg(windows)]
mod media;
#[cfg(windows)]
mod surface;
#[cfg(windows)]
mod windows_renderer;

#[cfg(windows)]
pub use gpu_video::GpuVideo;
#[cfg(windows)]
pub use media::{MediaDecoder, MediaError, MediaFrame};
#[cfg(windows)]
pub use windows_renderer::{RenderError, Renderer};

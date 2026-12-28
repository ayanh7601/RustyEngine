//! Renders an animated gradient into an existing window with wgpu (DX12).
//!
//! Everything that touches wgpu or Win32 is Windows-only. Other platforms get
//! just the uniform layout, so the workspace still builds and tests there.

mod shader;

#[cfg(windows)]
mod device;
#[cfg(windows)]
mod surface;
#[cfg(windows)]
mod windows_renderer;

#[cfg(windows)]
pub use windows_renderer::{RenderError, Renderer};

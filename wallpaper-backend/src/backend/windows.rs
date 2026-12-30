//! Windows `DesktopBackend`, modelled on lively-community/lively at commit
//! bbffe033a85e5b4b6f65e127bd01efef72ffa703. `file.cs:N` comments refer to it.

pub mod attach;
pub mod discovery;
pub mod recovery;
pub mod win32;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use super::{AttachOutcome, DesktopBackend, Hwnd, Layout, ShellTree, SurfaceHandle};
pub use discovery::ShellWindow;
pub use win32::Win32Ops;

#[cfg(windows)]
pub use win32::RealWin32;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackendError {
    #[error("shell discovery failed: {0} not found")]
    Missing(ShellWindow),
    #[error("could not move WorkerW {0:?} to the bottom of the z-order")]
    ZOrderRepairFailed(Hwnd),
    #[error("shell layout changed to {0:?}; surviving surfaces cannot be preserved")]
    LayoutChanged(Layout),
}

pub struct WindowsBackend<O: Win32Ops> {
    ops: O,
}

impl<O: Win32Ops> WindowsBackend<O> {
    pub fn new(ops: O) -> Self {
        Self { ops }
    }

    pub fn ops(&self) -> &O {
        &self.ops
    }

    /// Re-apply the raised-child Z-order. Call after `ShowWindow` if the host
    /// re-shows the window after `attach`.
    pub fn place_above_worker_w(&self, surface: &SurfaceHandle, shell: &ShellTree) -> bool {
        attach::place_above_worker_w(&self.ops, surface.hwnd(), shell.worker_w)
    }

    /// Discover then attach, keeping the reason when discovery fails. The
    /// surface is only borrowed, so the caller can retry with it.
    pub fn attach_to_current_shell(
        &self,
        surface: &SurfaceHandle,
    ) -> (AttachOutcome, Option<BackendError>) {
        match self.discover_shell() {
            Ok(shell) => (self.attach(surface, &shell), None),
            Err(error) => {
                tracing::warn!(%error, "cannot attach wallpaper");
                (AttachOutcome::DiscoveryFailed, Some(error))
            }
        }
    }
}

impl<O: Win32Ops> DesktopBackend for WindowsBackend<O> {
    type Error = BackendError;

    fn detect_layout(&self) -> Result<Layout, BackendError> {
        discovery::detect_layout(&self.ops)
    }

    fn discover_shell(&self) -> Result<ShellTree, BackendError> {
        discovery::discover_shell(&self.ops)
    }

    fn attach(&self, surface: &SurfaceHandle, shell: &ShellTree) -> AttachOutcome {
        attach::attach(&self.ops, surface, shell)
    }

    fn ensure_worker_w_z_order(&self, shell: &ShellTree) -> Result<(), BackendError> {
        attach::ensure_z_order(&self.ops, shell).map(|_| ())
    }
}

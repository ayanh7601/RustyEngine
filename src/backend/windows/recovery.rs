//! Explorer-restart, WorkerW-destroy and display-change handling.
//!
//! Host dependency (not implemented here): a window procedure and message loop
//! must (1) watch for the `TaskbarCreated` registered message and call
//! [`ExplorerPidTracker::on_taskbar_created`], and (2) install a WinEvent hook
//! for `EVENT_OBJECT_DESTROY` and feed it to [`WorkerWWatch`]. Core owns the
//! snapshot / close / recreate steps of a reset.

use super::attach::{ensure_z_order, place_after_def_view};
use super::discovery::discover_shell;
use super::{BackendError, Win32Ops};
use crate::backend::{Hwnd, Layout, ShellTree, SurfaceHandle};
use std::time::Duration;

const DISCOVERY_RETRY_DELAY: Duration = Duration::from_millis(500);
const OBJID_WINDOW: i32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEvent {
    /// TaskbarCreated broadcast with an Explorer PID change.
    ExplorerRestart { new_pid: u32 },
    /// WorkerW window destroyed.
    WorkerWDestroyed,
    /// WM_DISPLAYCHANGE.
    DisplayChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryAction {
    /// Core: snapshot, close wallpapers, call [`rebuild_shell_with_retry`],
    /// recreate from the snapshot. Scenes reload (WinDesktopCore.cs:581-610).
    ResetWallpaper,
    /// Call [`preserve_and_reposition`]. No scene reload.
    PreserveAndReposition,
    /// Not a shell failure: Core reconciles the display topology (placement,
    /// orphaned displays), then calls `ensure_worker_w_z_order`.
    DelegateToCore,
    /// Nothing to do.
    Ignore,
}

/// The `is_worker_w_parent` argument is authoritative over the copy in `layout`.
pub fn decide_recovery(
    event: ShellEvent,
    layout: Layout,
    is_worker_w_parent: bool,
) -> RecoveryAction {
    match event {
        ShellEvent::ExplorerRestart { .. } => RecoveryAction::ResetWallpaper,
        ShellEvent::WorkerWDestroyed => match layout {
            Layout::Raised { .. } if !is_worker_w_parent => RecoveryAction::PreserveAndReposition,
            _ => RecoveryAction::ResetWallpaper,
        },
        ShellEvent::DisplayChange => RecoveryAction::DelegateToCore,
    }
}

/// TaskbarCreated also fires on DPI changes, so compare the Explorer PID
/// (WndProcMsgWindow.xaml.cs:10-32, WinDesktopCore.cs:1100-1125).
#[derive(Debug)]
pub struct ExplorerPidTracker {
    last_pid: Option<u32>,
}

impl ExplorerPidTracker {
    /// Records the baseline PID. Create this at startup.
    pub fn new<O: Win32Ops + ?Sized>(ops: &O) -> Self {
        Self {
            last_pid: ops.get_explorer_pid(),
        }
    }

    pub fn on_taskbar_created<O: Win32Ops + ?Sized>(
        &mut self,
        ops: &O,
        layout: Layout,
        is_worker_w_parent: bool,
    ) -> RecoveryAction {
        match ops.get_explorer_pid() {
            Some(new_pid) if Some(new_pid) != self.last_pid => {
                self.last_pid = Some(new_pid);
                let event = ShellEvent::ExplorerRestart { new_pid };
                decide_recovery(event, layout, is_worker_w_parent)
            }
            Some(_) => RecoveryAction::Ignore,
            None => {
                tracing::warn!("TaskbarCreated received but Explorer PID is unavailable");
                RecoveryAction::Ignore
            }
        }
    }
}

/// One-shot filter for `EVENT_OBJECT_DESTROY` (WinDesktopCore.cs:249-279).
/// Build a new one with the new WorkerW after recovery.
#[derive(Debug)]
pub struct WorkerWWatch {
    worker_w: Option<Hwnd>,
}

impl WorkerWWatch {
    pub fn new(worker_w: Hwnd) -> Self {
        Self {
            worker_w: (!worker_w.is_null()).then_some(worker_w),
        }
    }

    pub fn on_object_destroyed(&mut self, hwnd: Hwnd, id_object: i32) -> Option<ShellEvent> {
        if id_object != OBJID_WINDOW || self.worker_w != Some(hwnd) {
            return None;
        }
        self.worker_w = None;
        Some(ShellEvent::WorkerWDestroyed)
    }
}

/// Discovery for a reset: one retry after 500 ms. Blocks the calling thread.
pub fn rebuild_shell_with_retry<O: Win32Ops + ?Sized>(
    ops: &O,
    worker_w_parent: bool,
) -> Result<ShellTree, BackendError> {
    discover_shell(ops, worker_w_parent).or_else(|error| {
        tracing::warn!(%error, "discovery failed; retrying once");
        ops.sleep(DISCOVERY_RETRY_DELAY);
        discover_shell(ops, worker_w_parent)
    })
}

#[derive(Debug)]
pub struct PreserveReport {
    /// The newly discovered tree; watch its `worker_w` next.
    pub shell: ShellTree,
    /// Surfaces that could not be repositioned.
    pub failed: Vec<Hwnd>,
}

/// Raised-child recovery: keep the existing windows, reorder them behind the
/// new DefView, then re-check WorkerW (WinDesktopCore.cs:249-279).
pub fn preserve_and_reposition<O: Win32Ops + ?Sized>(
    ops: &O,
    surfaces: &[SurfaceHandle],
    worker_w_parent: bool,
) -> Result<PreserveReport, BackendError> {
    let shell = discover_shell(ops, worker_w_parent)?;
    if shell.layout
        != (Layout::Raised {
            is_worker_w_parent: false,
        })
    {
        return Err(BackendError::LayoutChanged(shell.layout));
    }
    let failed = surfaces
        .iter()
        .map(SurfaceHandle::hwnd)
        .filter(|&h| h.is_null() || !place_after_def_view(ops, h, shell.def_view))
        .collect();
    ensure_z_order(ops, &shell)?;
    Ok(PreserveReport { shell, failed })
}

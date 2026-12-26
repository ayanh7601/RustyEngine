//! The three attach modes and `EnsureWorkerWZOrder`.

use super::win32::*;
use super::{BackendError, Win32Ops};
use crate::backend::{AttachOutcome, Hwnd, Layout, ShellTree, SurfaceHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachMode {
    Classic,
    RaisedChild,
    RaisedWorkerWParent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZOrder {
    NotApplicable,
    AlreadyLast,
    Repaired,
}

const Z_FLAGS: u32 = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;

pub fn mode_for_layout(layout: Layout, is_worker_w_parent: bool) -> Option<AttachMode> {
    match layout {
        Layout::Classic => Some(AttachMode::Classic),
        Layout::Raised if is_worker_w_parent => Some(AttachMode::RaisedWorkerWParent),
        Layout::Raised => Some(AttachMode::RaisedChild),
        Layout::Unknown => None,
    }
}

pub fn select_attach_mode(progman_ex_style: u32, is_worker_w_parent: bool) -> AttachMode {
    match (
        progman_ex_style & WS_EX_NOREDIRECTIONBITMAP != 0,
        is_worker_w_parent,
    ) {
        (false, _) => AttachMode::Classic,
        (true, false) => AttachMode::RaisedChild,
        (true, true) => AttachMode::RaisedWorkerWParent,
    }
}

/// Move `hwnd` directly behind DefView (WinDesktopCore.cs:1056-1067).
pub(super) fn place_after_def_view<O: Win32Ops + ?Sized>(
    ops: &O,
    hwnd: Hwnd,
    def_view: Hwnd,
) -> bool {
    ops.set_window_pos(hwnd, HwndInsertAfter::Window(def_view), 0, 0, 0, 0, Z_FLAGS)
}

/// WinDesktopCore.cs:1078-1098 and WindowUtil.cs:199-210.
pub fn ensure_z_order<O: Win32Ops + ?Sized>(
    ops: &O,
    shell: &ShellTree,
) -> Result<ZOrder, BackendError> {
    if mode_for_layout(shell.layout, shell.is_worker_w_parent) != Some(AttachMode::RaisedChild) {
        return Ok(ZOrder::NotApplicable);
    }
    let failed = BackendError::ZOrderRepairFailed(shell.worker_w);
    if shell.progman.is_null() || shell.worker_w.is_null() {
        return Err(failed);
    }
    // Deliberately the last *descendant*, not the last direct child.
    if ops.enum_child_windows(shell.progman).last() == Some(&shell.worker_w) {
        return Ok(ZOrder::AlreadyLast);
    }
    tracing::warn!("Unexpected WorkerW Z-order.");
    if ops.set_window_pos(shell.worker_w, HwndInsertAfter::Bottom, 0, 0, 0, 0, Z_FLAGS) {
        Ok(ZOrder::Repaired)
    } else {
        Err(failed)
    }
}

/// Pre-parent styling, raised-child only (WinDesktopCore.cs:1046-1054,
/// WindowUtil.cs:300-318). Godot fails if layering is applied after parenting.
fn prepare_child<O: Win32Ops + ?Sized>(ops: &O, hwnd: Hwnd) -> Option<()> {
    let style = ops.get_window_long(hwnd, GWL_STYLE)? as u32;
    ops.set_window_long(hwnd, GWL_STYLE, (style | WS_CHILD) as i32)?;
    let ex = ops.get_window_long(hwnd, GWL_EXSTYLE)? as u32;
    if ex & WS_EX_LAYERED == 0 {
        ops.set_window_long(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32)?;
    }
    ops.set_layered_window_attributes(hwnd, 0, 255, LWA_ALPHA)
        .then_some(())
}

pub fn attach<O: Win32Ops + ?Sized>(
    ops: &O,
    surface: &SurfaceHandle,
    shell: &ShellTree,
) -> AttachOutcome {
    let Some(mode) = mode_for_layout(shell.layout, shell.is_worker_w_parent) else {
        return AttachOutcome::DiscoveryFailed;
    };
    // A null parent would make SetParent "succeed" by moving to the desktop.
    if [shell.progman, shell.def_view, shell.worker_w]
        .iter()
        .any(|h| h.is_null())
    {
        return AttachOutcome::DiscoveryFailed;
    }
    let hwnd = surface.hwnd();
    if hwnd.is_null() {
        return AttachOutcome::AttachFailed;
    }

    let parent = match mode {
        AttachMode::RaisedChild => {
            if prepare_child(ops, hwnd).is_none() {
                tracing::warn!(?hwnd, "could not prepare surface for raised desktop");
                return AttachOutcome::AttachFailed;
            }
            shell.progman
        }
        AttachMode::Classic | AttachMode::RaisedWorkerWParent => shell.worker_w,
    };

    // Success means a non-NULL return (WindowUtil.cs:194-197).
    if ops.set_parent(hwnd, parent).is_none() {
        tracing::warn!(?hwnd, ?parent, ?mode, "SetParent failed");
        return AttachOutcome::AttachFailed;
    }

    if mode == AttachMode::RaisedChild && !place_after_def_view(ops, hwnd, shell.def_view) {
        tracing::warn!(
            ?hwnd,
            "parented, but could not order surface behind DefView"
        );
        return AttachOutcome::AttachFailed;
    }

    classify_z_order(ensure_z_order(ops, shell))
}

fn classify_z_order(result: Result<ZOrder, BackendError>) -> AttachOutcome {
    match result {
        Ok(ZOrder::NotApplicable | ZOrder::AlreadyLast) => AttachOutcome::Attached,
        Ok(ZOrder::Repaired) => AttachOutcome::AttachedButZOrderWrong,
        Err(error) => {
            tracing::error!(%error, "z-order repair failed");
            AttachOutcome::AttachedButZOrderUnrepaired
        }
    }
}

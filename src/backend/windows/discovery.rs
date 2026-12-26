//! Progman / DefView / WorkerW discovery and layout detection.

use super::win32::{GWL_EXSTYLE, GWL_STYLE, WS_EX_NOREDIRECTIONBITMAP};
use super::{BackendError, Win32Ops};
use crate::backend::{Hwnd, Layout, ShellTree};

/// Undocumented Progman message that asks the shell to create the WorkerW.
const SPAWN_WORKER_W: u32 = 0x052C;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellWindow {
    Progman,
    DefView,
    WorkerW,
}

impl std::fmt::Display for ShellWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

fn progman<O: Win32Ops + ?Sized>(ops: &O) -> Result<Hwnd, BackendError> {
    ops.find_progman()
        .ok_or(BackendError::Missing(ShellWindow::Progman))
}

/// Live extended style only, never the OS build (WinDesktopCore.cs:151-175).
fn layout_of<O: Win32Ops + ?Sized>(ops: &O, progman: Hwnd) -> Layout {
    match ops.get_extended_style(progman) {
        None => Layout::Unknown,
        Some(ex) if ex & WS_EX_NOREDIRECTIONBITMAP != 0 => Layout::Raised,
        Some(_) => Layout::Classic,
    }
}

pub fn detect_layout<O: Win32Ops + ?Sized>(ops: &O) -> Result<Layout, BackendError> {
    Ok(layout_of(ops, progman(ops)?))
}

/// Not pure: sends 0x052C, which may create windows in Explorer.
pub fn discover_shell<O: Win32Ops + ?Sized>(ops: &O) -> Result<ShellTree, BackendError> {
    let progman = progman(ops)?;
    let layout = layout_of(ops, progman);

    // WinDesktopCore.cs:177-217
    ops.send_message_timeout(progman, SPAWN_WORKER_W, 0xD, 0x1, 1000);

    let mut def_view = None;
    let mut worker_w = None;
    for top in ops.enum_top_level_windows() {
        if let Some(found) = ops.find_window_ex(Some(top), None, "SHELLDLL_DefView", None) {
            def_view = Some(found);
            // Last match wins, even if it has no following WorkerW.
            // Deliberate and Lively-faithful: WinDesktopCore.cs:177-217
            // overwrites workerW on every DefView match. Harmless for the raised
            // layout when Progman has a WorkerW child, because the override
            // just below replaces this result. Without that child, this value
            // is the fallback and does matter.
            worker_w = ops.find_window_ex(None, Some(top), "WorkerW", None);
        }
    }

    // WinDesktopCore.cs:199-230: raised desktop keeps DefView and WorkerW under
    // Progman. Where WorkerW is found decides `is_worker_w_parent`.
    let mut progman_child = None;
    if layout == Layout::Raised {
        def_view = ops.find_window_ex(Some(progman), None, "SHELLDLL_DefView", None);
        progman_child = ops.find_window_ex(Some(progman), None, "WorkerW", None);
    }
    let is_worker_w_parent = progman_child.is_none();
    let worker_w = progman_child.or(worker_w);

    tracing::debug!(
        ?progman,
        ?def_view,
        ?worker_w,
        ?layout,
        is_worker_w_parent,
        "shell discovery"
    );
    let tree = ShellTree {
        progman,
        def_view: def_view.ok_or(BackendError::Missing(ShellWindow::DefView))?,
        worker_w: worker_w.ok_or(BackendError::Missing(ShellWindow::WorkerW))?,
        layout,
        is_worker_w_parent,
    };
    log_tree(ops, &tree);
    Ok(tree)
}

/// Dumps handles, styles and enumeration order for runtime verification.
fn log_tree<O: Win32Ops + ?Sized>(ops: &O, tree: &ShellTree) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    let dump = |role: &str, index: Option<usize>, hwnd: Hwnd| {
        let style = ops.get_window_long(hwnd, GWL_STYLE).map(|v| v as u32);
        let ex_style = ops.get_window_long(hwnd, GWL_EXSTYLE).map(|v| v as u32);
        tracing::debug!(role, ?index, ?hwnd, ?style, ?ex_style, "shell window");
    };
    dump("progman", None, tree.progman);
    dump("def_view", None, tree.def_view);
    dump("worker_w", None, tree.worker_w);
    for (i, child) in ops.enum_child_windows(tree.progman).into_iter().enumerate() {
        dump("progman_descendant", Some(i), child);
    }
}

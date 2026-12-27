use super::attach::*;
use super::mock::{Call::*, *};
use super::recovery::*;
use super::win32::HwndInsertAfter::{Bottom, Window};
use super::win32::*;
use super::{BackendError, ShellWindow, WindowsBackend};
use crate::backend::{AttachOutcome, DesktopBackend, Hwnd, Layout, ShellTree, SurfaceHandle};

const FLAGS: u32 = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
// (layout, is_worker_w_parent)
const RAISED: (Layout, bool) = (Layout::Raised, false);
const RAISED_WP: (Layout, bool) = (Layout::Raised, true);
const CLASSIC: (Layout, bool) = (Layout::Classic, false);
const UNKNOWN: (Layout, bool) = (Layout::Unknown, false);

fn surface() -> SurfaceHandle {
    SurfaceHandle::from_raw(SURFACE)
}

fn tree((layout, is_worker_w_parent): (Layout, bool)) -> ShellTree {
    ShellTree {
        progman: PROGMAN,
        def_view: DEF_VIEW,
        worker_w: WORKER_W,
        layout,
        is_worker_w_parent,
    }
}

fn backend(mock: MockWin32) -> WindowsBackend<MockWin32> {
    WindowsBackend::new(mock)
}

fn attach_with(mock: MockWin32, layout: (Layout, bool)) -> (AttachOutcome, Vec<super::mock::Call>) {
    let b = backend(mock);
    let outcome = b.attach(&surface(), &tree(layout));
    (outcome, b.ops().calls())
}

// ---- recovery decision table ----

#[test]
fn explorer_restart_always_resets() {
    for layout in [Layout::Classic, Layout::Raised, Layout::Unknown] {
        for flag in [false, true] {
            let e = ShellEvent::ExplorerRestart { new_pid: 2 };
            assert_eq!(
                decide_recovery(e, layout, flag),
                RecoveryAction::ResetWallpaper
            );
        }
    }
}

#[test]
fn worker_w_destroyed_rows() {
    use RecoveryAction::*;
    let d = |l, f| decide_recovery(ShellEvent::WorkerWDestroyed, l, f);
    assert_eq!(d(Layout::Raised, false), PreserveAndReposition);
    assert_eq!(d(Layout::Raised, true), ResetWallpaper);
    assert_eq!(d(Layout::Classic, false), ResetWallpaper);
    assert_eq!(d(Layout::Classic, true), ResetWallpaper);
    assert_eq!(d(Layout::Unknown, false), ResetWallpaper);
}

#[test]
fn display_change_is_delegated_to_core() {
    for layout in [Layout::Classic, Layout::Raised] {
        for flag in [false, true] {
            assert_eq!(
                decide_recovery(ShellEvent::DisplayChange, layout, flag),
                RecoveryAction::DelegateToCore
            );
        }
    }
}

#[test]
fn taskbar_created_is_ignored_unless_the_pid_changes() {
    let m = MockWin32::raised();
    m.explorer_pid.set(Some(7));
    let mut tracker = ExplorerPidTracker::new(&m);
    for flag in [false, true] {
        for layout in [Layout::Classic, Layout::Raised] {
            assert_eq!(
                tracker.on_taskbar_created(&m, layout, flag),
                RecoveryAction::Ignore
            );
        }
    }
    m.explorer_pid.set(None);
    assert_eq!(
        tracker.on_taskbar_created(&m, Layout::Raised, false),
        RecoveryAction::Ignore
    );
    m.explorer_pid.set(Some(8));
    assert_eq!(
        tracker.on_taskbar_created(&m, Layout::Raised, false),
        RecoveryAction::ResetWallpaper
    );
    assert_eq!(
        tracker.on_taskbar_created(&m, Layout::Raised, false),
        RecoveryAction::Ignore
    );
}

#[test]
fn worker_w_watch_fires_once_for_the_watched_window_only() {
    let mut watch = WorkerWWatch::new(WORKER_W);
    assert!(watch.on_object_destroyed(OTHER, 0).is_none());
    assert!(watch.on_object_destroyed(WORKER_W, -4).is_none());
    assert!(matches!(
        watch.on_object_destroyed(WORKER_W, 0),
        Some(ShellEvent::WorkerWDestroyed)
    ));
    assert!(watch.on_object_destroyed(WORKER_W, 0).is_none());
}

#[test]
fn rebuild_retries_exactly_once_after_500ms() {
    let m = MockWin32::raised();
    m.progman_misses.set(1);
    assert!(rebuild_shell_with_retry(&m).is_ok());
    assert_eq!(m.calls().iter().filter(|c| **c == Sleep(500)).count(), 1);

    let m = MockWin32::raised();
    m.progman_misses.set(2);
    assert_eq!(
        rebuild_shell_with_retry(&m).unwrap_err(),
        BackendError::Missing(ShellWindow::Progman)
    );
    assert_eq!(m.calls().iter().filter(|c| **c == Sleep(500)).count(), 1);
}

#[test]
fn rebuild_does_not_sleep_when_discovery_succeeds() {
    let m = MockWin32::raised();
    rebuild_shell_with_retry(&m).unwrap();
    assert!(!m.calls().contains(&Sleep(500)));
}

#[test]
fn preserve_repositions_then_checks_z_order_without_reparenting() {
    let mut m = MockWin32::raised();
    m.descendants = vec![DEF_VIEW, SURFACE, WORKER_W];
    let surfaces = [surface(), SurfaceHandle::from_raw(OTHER)];
    let report = preserve_and_reposition(&m, &surfaces).unwrap();
    assert!(report.failed.is_empty());
    let calls: Vec<_> = m
        .calls()
        .into_iter()
        .filter(|c| !matches!(c, Message(..)))
        .collect();
    assert_eq!(
        calls,
        vec![
            Pos(SURFACE, Window(DEF_VIEW), [0; 4], FLAGS),
            Pos(OTHER, Window(DEF_VIEW), [0; 4], FLAGS),
            EnumChildren(PROGMAN),
        ]
    );
}

#[test]
fn preserve_reports_failed_surfaces() {
    let mut m = MockWin32::raised();
    m.fail_pos_of = Some(SURFACE);
    let report = preserve_and_reposition(&m, &[surface()]).unwrap();
    assert_eq!(report.failed, vec![SURFACE]);
}

#[test]
fn preserve_refuses_when_the_layout_changed() {
    let m = MockWin32::classic();
    assert_eq!(
        preserve_and_reposition(&m, &[surface()]).unwrap_err(),
        BackendError::LayoutChanged(Layout::Classic)
    );
}

// ---- layout selection ----

#[test]
fn attach_mode_follows_style_and_flag() {
    let bit = WS_EX_NOREDIRECTIONBITMAP;
    assert_eq!(select_attach_mode(0, false), AttachMode::Classic);
    assert_eq!(select_attach_mode(0, true), AttachMode::Classic);
    assert_eq!(
        select_attach_mode(bit | 0x80, false),
        AttachMode::RaisedChild
    );
    assert_eq!(
        select_attach_mode(bit, true),
        AttachMode::RaisedWorkerWParent
    );
    assert_eq!(mode_for_layout(Layout::Unknown, false), None);
}

#[test]
fn detect_layout_reads_progman_style_without_mutating() {
    let b = backend(MockWin32::classic());
    assert_eq!(b.detect_layout(), Ok(Layout::Classic));
    let b = backend(MockWin32::raised());
    assert_eq!(b.detect_layout(), Ok(Layout::Raised));
    assert!(b.ops().calls().is_empty());
}

#[test]
fn unreadable_style_is_unknown() {
    let mut m = MockWin32::raised();
    m.fail_read_ex_style = true;
    assert_eq!(backend(m).detect_layout(), Ok(Layout::Unknown));
}

// ---- discovery ----

#[test]
fn classic_discovery_sends_0x052c_and_finds_the_tree() {
    let b = backend(MockWin32::classic());
    let t = b.discover_shell().unwrap();
    assert_eq!(
        (t.progman, t.def_view, t.worker_w),
        (PROGMAN, DEF_VIEW, WORKER_W)
    );
    assert_eq!(b.ops().calls()[0], Message(PROGMAN, 0x052C, 0xD, 0x1, 1000));
}

#[test]
fn raised_discovery_replaces_classic_worker_w_with_progman_child() {
    let mut m = MockWin32::raised();
    m.windows.insert((None, Some(PROGMAN), "WorkerW"), OTHER);
    assert_eq!(backend(m).discover_shell().unwrap().worker_w, WORKER_W);
}

fn assert_missing(m: MockWin32, which: ShellWindow) {
    let (outcome, error) = backend(m).attach_to_current_shell(&surface());
    assert_eq!(outcome, AttachOutcome::DiscoveryFailed);
    assert_eq!(error, Some(BackendError::Missing(which)));
}

#[test]
fn missing_progman_is_identified() {
    let mut m = MockWin32::classic();
    m.progman = None;
    assert_missing(m, ShellWindow::Progman);
}

#[test]
fn missing_def_view_is_identified() {
    for mut m in [MockWin32::classic(), MockWin32::raised()] {
        m.windows.retain(|k, _| k.2 != "SHELLDLL_DefView");
        assert_missing(m, ShellWindow::DefView);
    }
}

#[test]
fn missing_worker_w_is_identified() {
    for mut m in [MockWin32::classic(), MockWin32::raised()] {
        m.windows.retain(|k, _| k.2 != "WorkerW");
        assert_missing(m, ShellWindow::WorkerW);
    }
}

#[test]
fn empty_enumeration_fails_classic_discovery() {
    let mut m = MockWin32::classic();
    m.top_level.clear();
    assert_missing(m, ShellWindow::DefView);
}

// ---- attach ordering ----

#[test]
fn raised_child_calls_are_in_exact_order() {
    let (outcome, calls) = attach_with(MockWin32::raised(), RAISED);
    assert_eq!(outcome, AttachOutcome::Attached);
    assert_eq!(
        calls,
        vec![
            SetLong(SURFACE, GWL_STYLE, WS_CHILD),
            SetLong(SURFACE, GWL_EXSTYLE, WS_EX_LAYERED),
            Layered(SURFACE, 0, 255, LWA_ALPHA),
            SetParent(SURFACE, PROGMAN),
            Pos(SURFACE, Window(DEF_VIEW), [0; 4], FLAGS),
            EnumChildren(PROGMAN),
        ]
    );
}

#[test]
fn style_bits_are_preserved_and_layered_is_not_added_twice() {
    let m = MockWin32::raised();
    m.longs
        .borrow_mut()
        .insert((SURFACE, GWL_STYLE), 0x1000_0000);
    m.longs
        .borrow_mut()
        .insert((SURFACE, GWL_EXSTYLE), WS_EX_LAYERED as i32);
    let (_, calls) = attach_with(m, RAISED);
    assert_eq!(
        calls[0],
        SetLong(SURFACE, GWL_STYLE, 0x1000_0000 | WS_CHILD)
    );
    assert_eq!(calls[1], Layered(SURFACE, 0, 255, LWA_ALPHA));
}

#[test]
fn classic_and_worker_w_parent_only_set_parent() {
    for (m, layout) in [
        (MockWin32::classic(), CLASSIC),
        (MockWin32::raised(), RAISED_WP),
    ] {
        let (outcome, calls) = attach_with(m, layout);
        assert_eq!(outcome, AttachOutcome::Attached);
        assert_eq!(calls, vec![SetParent(SURFACE, WORKER_W)]);
    }
}

// ---- outcome classification ----

#[test]
fn zero_set_parent_fails_every_mode_and_stops_there() {
    for layout in [CLASSIC, RAISED, RAISED_WP] {
        let mut m = MockWin32::raised();
        m.fail_set_parent = true;
        let (outcome, calls) = attach_with(m, layout);
        assert_eq!(outcome, AttachOutcome::AttachFailed);
        assert!(matches!(calls.last(), Some(SetParent(..))));
    }
}

#[test]
fn repaired_z_order_is_reported() {
    let mut m = MockWin32::raised();
    m.descendants = vec![WORKER_W, DEF_VIEW];
    let (outcome, calls) = attach_with(m, RAISED);
    assert_eq!(outcome, AttachOutcome::AttachedButZOrderWrong);
    assert_eq!(calls.last(), Some(&Pos(WORKER_W, Bottom, [0; 4], FLAGS)));
}

#[test]
fn failed_repair_is_still_parented_but_wrong() {
    let mut m = MockWin32::raised();
    m.descendants = vec![WORKER_W, DEF_VIEW];
    m.fail_pos_of = Some(WORKER_W);
    assert_eq!(
        attach_with(m, RAISED).0,
        AttachOutcome::AttachedButZOrderUnrepaired
    );
}

#[test]
fn any_failed_mutation_in_raised_child_is_attach_failed() {
    let mut cases: Vec<MockWin32> = (0..4).map(|_| MockWin32::raised()).collect();
    cases[0].fail_set_long = Some(GWL_STYLE);
    cases[1].fail_set_long = Some(GWL_EXSTYLE);
    cases[2].fail_layered = true;
    cases[3].fail_pos_of = Some(SURFACE);
    for (i, m) in cases.into_iter().enumerate() {
        let (outcome, calls) = attach_with(m, RAISED);
        assert_eq!(outcome, AttachOutcome::AttachFailed, "case {i}");
        if i < 3 {
            assert!(
                !calls.iter().any(|c| matches!(c, SetParent(..))),
                "case {i}"
            );
        }
    }
}

#[test]
fn null_handles_never_reach_win32() {
    let b = backend(MockWin32::raised());
    let mut t = tree(CLASSIC);
    t.worker_w = Hwnd(0); // SetParent(x, NULL) would detach to the desktop.
    assert_eq!(b.attach(&surface(), &t), AttachOutcome::DiscoveryFailed);
    assert_eq!(
        b.attach(&surface(), &tree(UNKNOWN)),
        AttachOutcome::DiscoveryFailed
    );
    let null = SurfaceHandle::from_raw(Hwnd(0));
    assert_eq!(b.attach(&null, &tree(RAISED)), AttachOutcome::AttachFailed);
    assert!(b.ops().calls().is_empty());
}

// ---- z-order verification ----

fn z_calls(descendants: Vec<Hwnd>, layout: (Layout, bool)) -> Vec<super::mock::Call> {
    let mut m = MockWin32::raised();
    m.descendants = descendants;
    let b = backend(m);
    b.ensure_worker_w_z_order(&tree(layout)).unwrap();
    b.ops().calls()
}

#[test]
fn z_order_repairs_only_when_worker_w_is_not_last() {
    assert_eq!(
        z_calls(vec![DEF_VIEW, WORKER_W], RAISED),
        vec![EnumChildren(PROGMAN)]
    );
    for list in [vec![WORKER_W, DEF_VIEW], vec![]] {
        assert_eq!(
            z_calls(list, RAISED),
            vec![EnumChildren(PROGMAN), Pos(WORKER_W, Bottom, [0; 4], FLAGS)]
        );
    }
}

#[test]
fn z_order_counts_grandchildren_like_lively() {
    // WorkerW is the bottom *direct* child, but its own child enumerates later.
    assert_eq!(z_calls(vec![DEF_VIEW, WORKER_W, OTHER], RAISED).len(), 2);
}

#[test]
fn z_order_is_skipped_outside_raised_child_layout() {
    assert!(z_calls(vec![], CLASSIC).is_empty());
    assert!(z_calls(vec![], RAISED_WP).is_empty());
}

#[test]
fn z_order_repair_failure_is_an_error() {
    let mut m = MockWin32::raised();
    m.descendants = vec![];
    m.fail_pos_of = Some(WORKER_W);
    assert_eq!(
        backend(m).ensure_worker_w_z_order(&tree(RAISED)),
        Err(BackendError::ZOrderRepairFailed(WORKER_W))
    );
}

// ---- derived is_worker_w_parent ----

/// Raised desktop where the only WorkerW is a top-level sibling of Progman.
fn raised_with_sibling_worker_w() -> MockWin32 {
    let mut m = MockWin32::raised();
    m.windows.remove(&(Some(PROGMAN), None, "WorkerW"));
    m.windows
        .insert((Some(PROGMAN), None, "SHELLDLL_DefView"), DEF_VIEW);
    m.windows.insert((None, Some(PROGMAN), "WorkerW"), OTHER);
    m
}

#[test]
fn progman_child_worker_w_is_not_worker_w_parent() {
    let t = backend(MockWin32::raised()).discover_shell().unwrap();
    assert_eq!((t.worker_w, t.is_worker_w_parent), (WORKER_W, false));
}

#[test]
fn top_level_sibling_worker_w_is_worker_w_parent() {
    let t = backend(raised_with_sibling_worker_w())
        .discover_shell()
        .unwrap();
    assert_eq!((t.worker_w, t.is_worker_w_parent), (OTHER, true));
}

#[test]
fn flag_is_rederived_after_the_tree_changes() {
    let before = rebuild_shell_with_retry(&raised_with_sibling_worker_w()).unwrap();
    let after = rebuild_shell_with_retry(&MockWin32::raised()).unwrap();
    assert!(before.is_worker_w_parent);
    assert!(!after.is_worker_w_parent);
}

// ---- live desktop smoke test ----

/// Runtime verification against a real shell (README, "Unresolved").
/// Run: `cargo test live_attach -- --ignored --nocapture`
/// Set `LIVE_ATTACH_HOLD_SECS` to keep the window alive for Spy++.
#[cfg(windows)]
mod live {
    use super::super::{attach::attach, discovery, RealWin32, Win32Ops};
    use crate::backend::{AttachOutcome, Hwnd, Layout, SurfaceHandle};
    use ::windows::core::w;
    use ::windows::Win32::Foundation::HWND;
    use ::windows::Win32::UI::WindowsAndMessaging as wm;
    use std::time::{Duration, Instant};

    /// Destroys the window even if an assertion panics.
    struct TestWindow(HWND);

    impl TestWindow {
        /// Never shown. Uses the built-in "Static" class, so nothing is registered.
        fn create() -> Self {
            // SAFETY: static strings; no parent, menu, instance or param.
            let hwnd = unsafe {
                wm::CreateWindowExW(
                    wm::WINDOW_EX_STYLE(0),
                    w!("Static"),
                    w!("wallpaper-backend smoke test"),
                    wm::WS_POPUP,
                    0,
                    0,
                    64,
                    64,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .expect("CreateWindowExW");
            Self(hwnd)
        }

        fn handle(&self) -> Hwnd {
            Hwnd(self.0 .0 as isize)
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: created by this thread and destroyed only here.
            let _ = unsafe { wm::DestroyWindow(self.0) };
        }
    }

    /// A parented window whose thread stops pumping can hang Explorer.
    fn pump_for(duration: Duration) {
        let end = Instant::now() + duration;
        let mut msg = wm::MSG::default();
        while Instant::now() < end {
            // SAFETY: `msg` is valid for both calls.
            while unsafe { wm::PeekMessageW(&mut msg, None, 0, 0, wm::PM_REMOVE) }.as_bool() {
                unsafe { wm::DispatchMessageW(&msg) };
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    #[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
    fn live_attach_smoke_test() {
        // Without a subscriber, the tree logged by `log_tree` is discarded.
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_test_writer()
            .try_init();

        let ops = RealWin32;
        let layout = discovery::detect_layout(&ops).expect("detect_layout");
        assert_ne!(layout, Layout::Unknown, "could not read Progman style");

        let shell = discovery::discover_shell(&ops).expect("discover_shell");
        println!("live shell tree: {shell:#x?}");

        let window = TestWindow::create();
        let surface = SurfaceHandle::from_raw(window.handle());
        println!("test surface: {:#x?}", surface.hwnd());

        let outcome = attach(&ops, &surface, &shell);
        println!("attach outcome: {outcome:?}");
        println!(
            "surface style {:#x?}, ex-style {:#x?}",
            ops.get_window_long(surface.hwnd(), super::GWL_STYLE),
            ops.get_extended_style(surface.hwnd()),
        );

        let hold = std::env::var("LIVE_ATTACH_HOLD_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        pump_for(Duration::from_secs(hold));

        assert!(
            matches!(
                outcome,
                AttachOutcome::Attached | AttachOutcome::AttachedButZOrderWrong
            ),
            "attach returned {outcome:?}"
        );
    }
}

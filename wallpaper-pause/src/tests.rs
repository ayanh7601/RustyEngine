use crate::*;
use std::collections::HashMap;

const A: &str = r"\\.\DISPLAY1";
const B: &str = r"\\.\DISPLAY2";

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

/// 1000x1000 with no taskbar, so percentages are easy to read.
fn display(id: &str, x: i32) -> DisplaySnapshot {
    DisplaySnapshot {
        id: id.into(),
        display_rect: rect(x, 0, 1000, 1000),
        working_area: rect(x, 0, 1000, 1000),
    }
}

/// An eligible window on display A.
fn window(hwnd: u64, r: Rect) -> WindowSnapshot {
    WindowSnapshot {
        hwnd,
        rect: r,
        monitor: A.into(),
        is_visible: true,
        is_cloaked: false,
        is_layered: false,
        is_minimized: false,
        is_tool_window: false,
        is_noactivate: false,
        is_appwindow: false,
        has_valid_rect: true,
        has_title: true,
        is_top_level: true,
        is_maximized: false,
        process_name: "app.exe".into(),
    }
}

fn full() -> WindowSnapshot {
    window(1, rect(0, 0, 1000, 1000))
}

fn small() -> WindowSnapshot {
    window(1, rect(0, 0, 100, 100))
}

fn maximized() -> WindowSnapshot {
    WindowSnapshot {
        is_maximized: true,
        ..small()
    }
}

/// Four side-by-side columns, each `w` wide and full height.
fn columns(w: i32) -> Vec<WindowSnapshot> {
    (0..4)
        .map(|i| window(i as u64 + 1, rect(i * w, 0, w, 1000)))
        .collect()
}

fn snapshot(windows: Vec<WindowSnapshot>) -> Snapshot {
    Snapshot {
        displays: vec![display(A, 0)],
        windows,
        system: SystemSnapshot {
            ac_online: true,
            ..SystemSnapshot::default()
        },
    }
}

fn two_displays(windows: Vec<WindowSnapshot>) -> Snapshot {
    let mut s = snapshot(windows);
    s.displays.push(display(B, 1000));
    s
}

fn config(strategy: Strategy) -> PauseConfig {
    PauseConfig {
        strategy,
        ..PauseConfig::default()
    }
}

fn per(entries: &[(&str, bool)]) -> PauseDecision {
    PauseDecision::PerDisplay(
        entries
            .iter()
            .map(|(id, p)| (id.to_string(), *p))
            .collect::<HashMap<_, _>>(),
    )
}

/// Single-display verdict.
fn paused(s: &Snapshot, c: &PauseConfig) -> bool {
    match evaluate(s, c) {
        PauseDecision::PauseAll => true,
        PauseDecision::PlayAll => false,
        PauseDecision::PerDisplay(map) => map[A],
    }
}

fn grid(windows: Vec<WindowSnapshot>) -> bool {
    paused(&snapshot(windows), &config(Strategy::Grid))
}

// ---- eligibility ----

fn assert_ignored(spoil: impl Fn(&mut WindowSnapshot)) {
    let mut w = WindowSnapshot {
        is_maximized: true,
        ..full()
    };
    assert!(grid(vec![w.clone()]), "control window must pause");
    spoil(&mut w);
    for strategy in [Strategy::Grid, Strategy::AllProcess] {
        assert!(!paused(&snapshot(vec![w.clone()]), &config(strategy)));
    }
}

#[test]
fn invisible_is_ignored() {
    assert_ignored(|w| w.is_visible = false);
}

#[test]
fn cloaked_is_ignored() {
    assert_ignored(|w| w.is_cloaked = true);
}

#[test]
fn layered_is_ignored() {
    assert_ignored(|w| w.is_layered = true);
}

#[test]
fn minimized_is_ignored() {
    assert_ignored(|w| w.is_minimized = true);
}

#[test]
fn tool_window_is_ignored() {
    assert_ignored(|w| w.is_tool_window = true);
}

#[test]
fn noactivate_without_appwindow_is_ignored() {
    assert_ignored(|w| w.is_noactivate = true);
    let w = WindowSnapshot {
        is_noactivate: true,
        is_appwindow: true,
        ..full()
    };
    assert!(grid(vec![w]));
}

#[test]
fn invalid_rect_or_untitled_is_ignored() {
    assert_ignored(|w| w.has_valid_rect = false);
    assert_ignored(|w| w.has_title = false);
}

#[test]
fn owned_window_is_ignored() {
    assert_ignored(|w| w.is_top_level = false);
}

// ---- grid ----

#[test]
fn grid_maximized_pauses() {
    assert!(grid(vec![maximized()]));
}

#[test]
fn grid_single_95_percent_window_pauses() {
    // The working area is far larger, so only the display-rect fast path fires.
    let mut s = snapshot(vec![window(1, rect(0, 0, 1000, 950))]);
    s.displays[0].working_area = rect(0, 0, 4000, 4000);
    assert!(paused(&s, &config(Strategy::Grid)));
}

#[test]
fn grid_single_94_percent_window_plays() {
    // 4700 is a whole number of tiles, so the union is exactly 94% too.
    let mut s = snapshot(vec![window(1, rect(0, 0, 4700, 1000))]);
    s.displays[0].display_rect = rect(0, 0, 5000, 1000);
    s.displays[0].working_area = rect(0, 0, 5000, 1000);
    assert!(!paused(&s, &config(Strategy::Grid)));
}

#[test]
fn grid_partial_tiles_count_as_covered() {
    // 94% of the display, but it touches every row of tiles bar one.
    assert!(grid(vec![window(1, rect(0, 0, 1000, 940))]));
}

#[test]
fn grid_unions_side_by_side_windows() {
    assert!(grid(columns(250)));
}

#[test]
fn grid_90_percent_union_plays() {
    assert!(!grid(columns(225)));
}

#[test]
fn grid_handles_tiny_areas_and_zero_tile_size() {
    let mut s = snapshot(vec![window(1, rect(0, 0, 10, 10))]);
    s.displays[0].display_rect = rect(0, 0, 30, 30);
    s.displays[0].working_area = rect(0, 0, 30, 30);
    let mut c = config(Strategy::Grid);
    assert!(paused(&s, &c), "one tile, and it is touched");
    c.tile_size = 0; // treated as 1
    assert!(!paused(&s, &c));
    s.displays[0].working_area = rect(0, 0, 0, 0);
    assert!(!paused(&s, &c), "no tiles never pauses");
}

#[test]
fn grid_uses_the_working_area_of_an_offset_display() {
    let mut s = snapshot(columns(250));
    s.displays = vec![display(A, -1000)];
    for w in &mut s.windows {
        w.rect.x -= 1000;
        w.rect.h = 900;
    }
    assert!(!paused(&s, &config(Strategy::Grid)));
    s.displays[0].working_area.h = 900;
    assert!(paused(&s, &config(Strategy::Grid)));
}

// ---- all process ----

#[test]
fn all_process_95_percent_window_pauses() {
    let s = snapshot(vec![window(1, rect(0, 0, 950, 1000))]);
    assert!(paused(&s, &config(Strategy::AllProcess)));
}

#[test]
fn all_process_does_not_union() {
    assert!(!paused(
        &snapshot(columns(250)),
        &config(Strategy::AllProcess)
    ));
}

#[test]
fn all_process_maximized_pauses() {
    assert!(paused(
        &snapshot(vec![maximized()]),
        &config(Strategy::AllProcess)
    ));
}

// ---- foreground ----

fn foreground(w: WindowSnapshot, fg: u64, focused: bool) -> bool {
    let mut s = snapshot(vec![w]);
    s.system.foreground_hwnd = Some(fg);
    let mut c = config(Strategy::ForegroundProcess);
    c.focused_app_pause = focused;
    paused(&s, &c)
}

#[test]
fn foreground_covering_window_pauses() {
    assert!(foreground(full(), 1, true));
    assert!(foreground(full(), 1, false));
}

#[test]
fn foreground_small_window_pauses_under_focused_rule() {
    assert!(foreground(small(), 1, true));
}

#[test]
fn foreground_small_window_plays_without_focused_rule() {
    assert!(!foreground(small(), 1, false));
    let mut s = snapshot(vec![full()]);
    s.system.foreground_hwnd = Some(1);
    let mut c = config(Strategy::ForegroundProcess);
    c.fullscreen_pause = false;
    c.focused_app_pause = true;
    assert!(!paused(&s, &c), "fullscreen_pause gates both rules");
}

#[test]
fn foreground_unknown_hwnd_plays() {
    assert!(!foreground(full(), 99, true));
}

// ---- game mode ----

fn game(state: Option<NotificationState>) -> bool {
    let mut s = snapshot(vec![]);
    s.system.notification_state = state;
    paused(&s, &config(Strategy::GameMode))
}

#[test]
fn game_mode_d3d_full_screen_pauses() {
    assert!(game(Some(NotificationState::RunningD3dFullScreen)));
}

#[test]
fn game_mode_other_state_plays() {
    assert!(!game(Some(NotificationState::Other)));
}

#[test]
fn game_mode_failed_query_plays() {
    assert!(!game(None));
}

// ---- gates ----

fn gate(
    set: impl Fn(&mut SystemSnapshot),
    enable: impl Fn(&mut PauseConfig),
) -> (PauseDecision, PauseDecision) {
    let mut s = snapshot(vec![]);
    set(&mut s.system);
    let off = evaluate(&s, &PauseConfig::default());
    let mut c = PauseConfig::default();
    enable(&mut c);
    (off, evaluate(&s, &c))
}

#[test]
fn battery_gate() {
    let (off, on) = gate(|s| s.ac_online = false, |c| c.battery_pause = true);
    assert_eq!(off, per(&[(A, false)]));
    assert_eq!(on, PauseDecision::PauseAll);
}

#[test]
fn battery_saver_gate() {
    let (off, on) = gate(
        |s| s.battery_saver_on = true,
        |c| c.battery_saver_pause = true,
    );
    assert_eq!(off, per(&[(A, false)]));
    assert_eq!(on, PauseDecision::PauseAll);
}

#[test]
fn remote_session_gate() {
    let (off, on) = gate(
        |s| s.is_remote_session = true,
        |c| c.remote_desktop_pause = true,
    );
    assert_eq!(off, per(&[(A, false)]));
    assert_eq!(on, PauseDecision::PauseAll);
}

fn rule(action: AppAction) -> PauseConfig {
    PauseConfig {
        app_rules: vec![AppRule {
            app_name: "APP.exe".into(),
            action,
        }],
        ..PauseConfig::default()
    }
}

#[test]
fn pause_rule_matches_case_insensitively_on_eligible_windows() {
    let mut s = snapshot(vec![small()]);
    assert_eq!(
        evaluate(&s, &rule(AppAction::Pause)),
        PauseDecision::PauseAll
    );
    s.windows[0].is_visible = false;
    assert_eq!(evaluate(&s, &rule(AppAction::Pause)), per(&[(A, false)]));
}

#[test]
fn ignore_and_kill_rules_do_nothing() {
    for action in [AppAction::Ignore, AppAction::Kill] {
        let s = snapshot(vec![small()]);
        assert_eq!(evaluate(&s, &rule(action)), per(&[(A, false)]));
    }
}

// ---- aggregation ----

fn aggregate(
    windows: Vec<WindowSnapshot>,
    arrangement: Arrangement,
    display_pause: DisplayPause,
) -> PauseDecision {
    let c = PauseConfig {
        arrangement,
        display_pause,
        ..PauseConfig::default()
    };
    evaluate(&two_displays(windows), &c)
}

#[test]
fn per_per_returns_a_map() {
    let d = aggregate(vec![full()], Arrangement::Per, DisplayPause::Per);
    assert_eq!(d, per(&[(A, true), (B, false)]));
}

#[test]
fn per_all_pauses_everything_for_one_covered_display() {
    let d = aggregate(vec![full()], Arrangement::Per, DisplayPause::All);
    assert_eq!(d, PauseDecision::PauseAll);
    let d = aggregate(vec![], Arrangement::Per, DisplayPause::All);
    assert_eq!(d, PauseDecision::PlayAll);
}

#[test]
fn span_per_needs_every_display_covered() {
    let d = aggregate(vec![full()], Arrangement::Span, DisplayPause::Per);
    assert_eq!(d, PauseDecision::PlayAll);
}

#[test]
fn span_per_pauses_when_both_are_covered() {
    let mut other = window(2, rect(1000, 0, 1000, 1000));
    other.monitor = B.into();
    let d = aggregate(vec![full(), other], Arrangement::Span, DisplayPause::Per);
    assert_eq!(d, PauseDecision::PauseAll);
}

#[test]
fn duplicate_forces_all() {
    let d = aggregate(vec![full()], Arrangement::Duplicate, DisplayPause::Per);
    assert_eq!(d, PauseDecision::PauseAll);
}

// ---- edges ----

#[test]
fn empty_window_list_plays_but_gates_still_fire() {
    let mut s = snapshot(vec![]);
    let c = PauseConfig {
        battery_pause: true,
        ..PauseConfig::default()
    };
    assert_eq!(evaluate(&s, &c), per(&[(A, false)]));
    s.system.ac_online = false;
    assert_eq!(evaluate(&s, &c), PauseDecision::PauseAll);
}

#[test]
fn empty_display_list_plays() {
    let mut s = snapshot(vec![full()]);
    s.displays.clear();
    for arrangement in [Arrangement::Per, Arrangement::Span, Arrangement::Duplicate] {
        let c = PauseConfig {
            arrangement,
            ..PauseConfig::default()
        };
        assert_eq!(evaluate(&s, &c), PauseDecision::PlayAll);
    }
}

#[test]
fn ineligible_desktop_foreground_plays() {
    let desktop = WindowSnapshot {
        is_tool_window: true,
        ..full()
    };
    assert!(!foreground(desktop, 1, true));
}

#[test]
fn spanning_window_counts_only_for_its_assigned_monitor() {
    let wide = window(1, rect(0, 0, 2000, 1000));
    let d = aggregate(vec![wide], Arrangement::Per, DisplayPause::Per);
    assert_eq!(d, per(&[(A, true), (B, false)]));
}

#[test]
fn exactly_95_percent_union_pauses() {
    // Two halves, so neither reaches the single-window fast path.
    let halves = vec![
        window(1, rect(0, 0, 500, 950)),
        window(2, rect(500, 0, 500, 950)),
    ];
    assert!(grid(halves));
}

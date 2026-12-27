//! The pause decision, modelled on Lively at commit bbffe033.

use crate::types::*;
use std::collections::HashMap;

pub fn evaluate(snapshot: &Snapshot, config: &PauseConfig) -> PauseDecision {
    if gated(snapshot, config) {
        return PauseDecision::PauseAll;
    }
    // "All displays covered" would be vacuously true for an empty list.
    if snapshot.displays.is_empty() {
        return PauseDecision::PlayAll;
    }
    aggregate(per_display(snapshot, config), config)
}

/// Step 0: conditions that pause everything.
fn gated(snapshot: &Snapshot, config: &PauseConfig) -> bool {
    let system = &snapshot.system;
    (config.battery_pause && !system.ac_online)
        || (config.battery_saver_pause && system.battery_saver_on)
        || (config.remote_desktop_pause && system.is_remote_session)
        || snapshot.windows.iter().filter(|w| eligible(w)).any(|w| {
            let name = w.process_name.to_lowercase();
            config
                .app_rules
                .iter()
                .any(|r| r.action == AppAction::Pause && r.app_name.to_lowercase() == name)
        })
}

/// Step 1.
fn eligible(w: &WindowSnapshot) -> bool {
    w.is_visible
        && !w.is_cloaked
        && !w.is_layered
        && !w.is_minimized
        && !w.is_tool_window
        && (!w.is_noactivate || w.is_appwindow)
        && w.has_valid_rect
        && w.has_title
        && w.is_top_level
}

/// Step 2.
fn per_display(snapshot: &Snapshot, config: &PauseConfig) -> HashMap<MonitorId, bool> {
    let system = &snapshot.system;
    let foreground = system.foreground_hwnd.and_then(|fg| {
        snapshot
            .windows
            .iter()
            .find(|w| w.hwnd == fg && eligible(w))
    });

    snapshot
        .displays
        .iter()
        .map(|d| {
            let windows = || {
                snapshot
                    .windows
                    .iter()
                    .filter(|w| eligible(w) && w.monitor == d.id)
            };
            let fills = |w: &WindowSnapshot| w.is_maximized || covers(w.rect, d.display_rect);
            let paused = match config.strategy {
                Strategy::Grid => {
                    windows().any(fills)
                        || grid_covered(
                            d.working_area,
                            windows().map(|w| w.rect),
                            config.tile_size,
                            config.threshold,
                        )
                }
                Strategy::AllProcess => windows().any(fills),
                Strategy::ForegroundProcess => foreground.is_some_and(|w| {
                    w.monitor == d.id
                        && config.fullscreen_pause
                        && (config.focused_app_pause || covers(w.rect, d.display_rect))
                }),
                Strategy::GameMode => {
                    system.notification_state == Some(NotificationState::RunningD3dFullScreen)
                }
            };
            (d.id.clone(), paused)
        })
        .collect()
}

/// Step 3.
fn aggregate(map: HashMap<MonitorId, bool>, config: &PauseConfig) -> PauseDecision {
    let display_pause = match config.arrangement {
        Arrangement::Duplicate => DisplayPause::All,
        _ => config.display_pause,
    };
    let all = |paused| {
        if paused {
            PauseDecision::PauseAll
        } else {
            PauseDecision::PlayAll
        }
    };
    match display_pause {
        DisplayPause::All => all(map.values().any(|&p| p)),
        DisplayPause::Per if config.arrangement == Arrangement::Span => {
            all(map.values().all(|&p| p))
        }
        DisplayPause::Per => PauseDecision::PerDisplay(map),
    }
}

/// Half-open edges, widened to i64 so extreme coordinates cannot overflow.
fn intersection_area(a: Rect, b: Rect) -> i64 {
    let side = |a0: i32, al: i32, b0: i32, bl: i32| {
        let end = (i64::from(a0) + i64::from(al)).min(i64::from(b0) + i64::from(bl));
        (end - i64::from(a0.max(b0))).max(0)
    };
    side(a.x, a.w, b.x, b.w) * side(a.y, a.h, b.y, b.h)
}

/// At least 95% of `display` lies under `window`.
fn covers(window: Rect, display: Rect) -> bool {
    let area = i64::from(display.w.max(0)) * i64::from(display.h.max(0));
    area > 0 && intersection_area(window, display) * 100 >= area * 95
}

/// Union coverage in tiles. A tile touched at all counts as covered. Edge tiles
/// are clipped to the area, so windows outside it cover nothing.
fn grid_covered(
    area: Rect,
    windows: impl Iterator<Item = Rect>,
    tile_size: u32,
    threshold: f32,
) -> bool {
    let tile = i32::try_from(tile_size.max(1)).unwrap_or(i32::MAX);
    if area.w <= 0 || area.h <= 0 {
        return false;
    }
    let cols = (area.w - 1) / tile + 1;
    let rows = (area.h - 1) / tile + 1;
    let windows: Vec<Rect> = windows.collect();

    let mut covered = 0u64;
    for row in 0..rows {
        for col in 0..cols {
            let cell = Rect {
                x: area.x + col * tile,
                y: area.y + row * tile,
                w: tile.min(area.w - col * tile),
                h: tile.min(area.h - row * tile),
            };
            covered += u64::from(windows.iter().any(|&w| intersection_area(w, cell) > 0));
        }
    }
    let total = cols as u64 * rows as u64;
    (total - covered) as f32 / total as f32 <= threshold
}

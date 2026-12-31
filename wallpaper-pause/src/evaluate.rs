//! One ordered list of checks. The first that matches is the reason.

use crate::settings::{Algorithm, Settings};
use crate::types::*;

/// Why the wallpaper on `display` should pause, or `None` to keep playing.
pub fn evaluate(snapshot: &Snapshot, settings: &Settings, display: &str) -> Option<String> {
    let system = &snapshot.system;
    if settings.battery_pause && !system.ac_online {
        return Some("running on battery".into());
    }
    if settings.battery_saver_pause && system.battery_saver_on {
        return Some("battery saver is on".into());
    }
    if settings.remote_desktop_pause && system.is_remote_session {
        return Some("remote desktop session".into());
    }

    let rule = |w: &WindowSnapshot| {
        let name = w.process_name.to_lowercase();
        settings
            .rules
            .iter()
            .find(|r| r.app == name)
            .map(|r| r.pause)
    };
    let open: Vec<&WindowSnapshot> = snapshot
        .windows
        .iter()
        .filter(|w| {
            w.is_visible
                && !w.is_cloaked
                && !w.is_minimized
                && !w.is_tool_window
                && w.has_valid_rect
        })
        .collect();
    if let Some(w) = open.iter().find(|w| rule(w) == Some(true)) {
        return Some(format!("{} is open", w.process_name));
    }
    let front = open
        .iter()
        .find(|w| Some(w.hwnd) == system.foreground_hwnd)
        .copied();
    let front_ignored = front.is_some_and(|w| rule(w) == Some(false));
    let open: Vec<_> = open.into_iter().filter(|w| rule(w).is_none()).collect();
    let front = front.filter(|_| !front_ignored);

    if settings.game_mode {
        if !front_ignored
            && system.notification_state == Some(NotificationState::RunningD3dFullScreen)
        {
            return Some("Game Mode: exclusive fullscreen".into());
        }
        let listed = open.iter().find(|w| {
            let mut games = settings.games.iter();
            games.any(|game| game.eq_ignore_ascii_case(&w.process_name))
        });
        if let Some(w) = listed {
            return Some(format!("Game Mode: {}", w.process_name));
        }
        // The desktop (explorer) always covers the screen, so it never counts.
        let borderless = front.filter(|w| {
            settings.game_mode_borderless
                && !w.process_name.eq_ignore_ascii_case("explorer.exe")
                && snapshot.displays.iter().any(|d| {
                    let (a, b) = (w.rect, d.display_rect);
                    a.x <= b.x && a.y <= b.y && a.x + a.w >= b.x + b.w && a.y + a.h >= b.y + b.h
                })
        });
        if let Some(w) = borderless {
            return Some(format!("Game Mode: fullscreen {}", w.process_name));
        }
    }

    let screen = snapshot.displays.iter().find(|d| d.id == display)?;
    // Windows that count towards covering this display.
    let here: Vec<_> = open
        .iter()
        .filter(|w| {
            w.monitor == display
                && !w.is_layered
                && (!w.is_noactivate || w.is_appwindow)
                && w.has_title
                && w.is_top_level
        })
        .collect();
    let fills = |w: &WindowSnapshot| w.is_maximized || covers(w.rect, screen.display_rect);
    let filled_by = match settings.pause_algorithm {
        Algorithm::Off => return None,
        Algorithm::Foreground => here
            .iter()
            .find(|w| Some(w.hwnd) == system.foreground_hwnd && fills(w)),
        _ => here.iter().find(|w| fills(w)),
    };
    if let Some(w) = filled_by {
        return Some(format!("{} fills the screen", w.process_name));
    }
    let tiled = settings.pause_algorithm == Algorithm::Grid
        && grid_covered(screen.working_area, here.iter().map(|w| w.rect).collect());
    tiled.then(|| "windows cover the desktop".into())
}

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

/// At least 95% of the 50px tiles are touched by some window.
fn grid_covered(area: Rect, windows: Vec<Rect>) -> bool {
    const TILE: i32 = 50;
    if area.w <= 0 || area.h <= 0 {
        return false;
    }
    let (cols, rows) = ((area.w - 1) / TILE + 1, (area.h - 1) / TILE + 1);
    let mut covered = 0i64;
    for row in 0..rows {
        for col in 0..cols {
            let cell = Rect {
                x: area.x + col * TILE,
                y: area.y + row * TILE,
                w: TILE.min(area.w - col * TILE),
                h: TILE.min(area.h - row * TILE),
            };
            covered += i64::from(windows.iter().any(|&w| intersection_area(w, cell) > 0));
        }
    }
    covered * 100 >= i64::from(cols) * i64::from(rows) * 95
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Rule;

    const SCREEN: Rect = Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };

    fn snapshot(process: &str, rect: Rect) -> Snapshot {
        Snapshot {
            displays: vec![DisplaySnapshot {
                id: "one".into(),
                display_rect: SCREEN,
                working_area: Rect { h: 1032, ..SCREEN },
            }],
            windows: vec![WindowSnapshot {
                hwnd: 1,
                rect,
                monitor: "one".into(),
                is_visible: true,
                is_cloaked: false,
                is_layered: false,
                is_minimized: false,
                is_tool_window: false,
                is_noactivate: false,
                is_appwindow: true,
                has_valid_rect: true,
                has_title: true,
                is_top_level: true,
                is_maximized: false,
                process_name: process.into(),
            }],
            system: SystemSnapshot {
                foreground_hwnd: Some(1),
                ac_online: true,
                ..Default::default()
            },
        }
    }

    const SMALL: Rect = Rect {
        w: 400,
        h: 300,
        ..SCREEN
    };

    fn run(snapshot: &Snapshot, settings: &Settings) -> Option<String> {
        evaluate(snapshot, settings, "one")
    }

    #[test]
    fn window_algorithms() {
        let mut settings = Settings::default();
        assert_eq!(run(&snapshot("a.exe", SMALL), &settings), None);
        assert!(run(&snapshot("a.exe", SCREEN), &settings).is_some());
        settings.pause_algorithm = Algorithm::Off;
        assert_eq!(run(&snapshot("a.exe", SCREEN), &settings), None);
    }

    #[test]
    fn system_rules_and_game_mode() {
        let mut settings = Settings {
            pause_algorithm: Algorithm::Off,
            game_mode: true,
            games: vec!["Game.exe".into()],
            ..Default::default()
        };
        assert!(run(&snapshot("game.exe", SMALL), &settings).is_some());
        assert!(run(&snapshot("a.exe", SCREEN), &settings).is_some());
        assert_eq!(run(&snapshot("explorer.exe", SCREEN), &settings), None);
        settings.rules = vec![Rule {
            app: "a.exe".into(),
            pause: false,
        }];
        assert_eq!(run(&snapshot("a.exe", SCREEN), &settings), None);
        settings.rules[0].pause = true;
        assert!(run(&snapshot("a.exe", SMALL), &settings).is_some());
        let mut unplugged = snapshot("b.exe", SMALL);
        unplugged.system.ac_online = false;
        assert!(run(&unplugged, &settings).is_some());
    }
}

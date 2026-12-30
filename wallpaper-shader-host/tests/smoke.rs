//! Runs the real binary against the live desktop.
#![cfg(windows)]

use std::process::Command;
use std::sync::{Mutex, PoisonError};

/// Two hosts on one desktop would interfere with each other.
static DESKTOP: Mutex<()> = Mutex::new(());

/// Runs the host for three seconds and returns its log after common checks.
fn run_host(extra: &[&str]) -> String {
    let _guard = DESKTOP.lock().unwrap_or_else(PoisonError::into_inner);
    let out = Command::new(env!("CARGO_BIN_EXE_wallpaper-shader-host"))
        .args(["--run-for-seconds", "3", "--debug"])
        .args(extra)
        .output()
        .expect("could not start wallpaper-host");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    println!("{log}");

    assert!(out.status.success(), "host exited with {}", out.status);
    assert!(log.contains("attach outcome: Attached"));
    assert!(log.contains("pause decision: paused="));
    assert!(log.contains("exiting after painting"));
    log
}

fn assert_icons_above_wallpaper(log: &str) {
    let order: Vec<&str> = log
        .lines()
        .filter_map(|line| {
            line.split_once("progman child z-order:")
                .map(|(_, rest)| rest)
        })
        .collect();
    let position = |role: &str| {
        order
            .iter()
            .position(|line| line.contains(&format!("role={role} ")))
            .unwrap_or_else(|| panic!("missing {role} in Progman Z-order snapshot:\n{log}"))
    };
    let def_view = position("def_view");
    let wallpaper = position("wallpaper");
    let worker_w = position("worker_w");
    assert!(
        def_view < wallpaper && wallpaper < worker_w,
        "expected DefView above wallpaper above WorkerW; snapshot: {order:?}"
    );
}

#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn host_paints_with_gdi() {
    let log = run_host(&["--no-wgpu"]);
    assert!(log.contains("painting with GDI fallback"));
}

/// Passes on either outcome; the log says which one happened.
#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn host_tries_wgpu_and_survives_either_way() {
    let log = run_host(&[]);
    assert!(
        log.contains("wgpu surface configured") || log.contains("wgpu surface creation failed")
    );
}

#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn host_keeps_icons_above_wallpaper() {
    let log = run_host(&[]);
    assert_icons_above_wallpaper(&log);
}

#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn host_loads_scene_package() {
    let scene = concat!(env!("CARGO_MANIFEST_DIR"), "/../scenes/aurora");
    let log = run_host(&["--scene", scene]);
    assert!(log.contains("scene loaded: name=Aurora"));
    assert!(
        log.contains("wgpu surface configured") || log.contains("wgpu surface creation failed")
    );
}

#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn host_falls_back_on_bad_scene() {
    let log = run_host(&["--scene", "/nonexistent"]);
    assert!(log.contains("scene load failed:"));
    assert!(log.contains("using built-in gradient"));
    assert!(
        log.contains("wgpu surface configured") || log.contains("wgpu surface creation failed")
    );
}

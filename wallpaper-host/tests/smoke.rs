//! Runs the media host against the live desktop.
#![cfg(windows)]

use std::process::Command;
use std::sync::{Mutex, PoisonError};

static DESKTOP: Mutex<()> = Mutex::new(());
const MEDIA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../wallpaper-ui/assets/app.png"
);

fn run_host(extra: &[&str]) -> String {
    let _guard = DESKTOP.lock().unwrap_or_else(PoisonError::into_inner);
    let out = Command::new(env!("CARGO_BIN_EXE_wallpaper-host"))
        .args(["--run-for-seconds", "3", "--debug", "--media", MEDIA])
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

#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn media_host_paints_with_gdi() {
    let log = run_host(&[]);
    assert!(log.contains("video host: using CPU fallback"));
}

#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn media_host_keeps_icons_above_wallpaper() {
    let log = run_host(&[]);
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
    assert!(position("def_view") < position("wallpaper"));
    assert!(position("wallpaper") < position("worker_w"));
}

#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn host_reads_config_file() {
    let _guard = DESKTOP.lock().unwrap_or_else(PoisonError::into_inner);
    let root = std::env::temp_dir().join(format!("rusty-wallpaper-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let config = root.join("config.toml");
    let rules = root.join("app_rules.toml");
    std::fs::write(
        &config,
        "pause_algorithm = \"grid\"\nbattery_pause = false\n",
    )
    .unwrap();
    std::fs::write(&rules, "rules = []\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_wallpaper-host"))
        .args(["--run-for-seconds", "2", "--debug", "--media", MEDIA])
        .arg("--config")
        .arg(&config)
        .arg("--app-rules")
        .arg(&rules)
        .output()
        .expect("could not start wallpaper-host");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    println!("{log}");
    assert!(out.status.success(), "host exited with {}", out.status);
    assert!(log.contains("pause configuration loaded"));
    assert!(log.contains("strategy=Grid"));
    assert!(log.contains("pause decision: paused=false"));
    let _ = std::fs::remove_dir_all(root);
}

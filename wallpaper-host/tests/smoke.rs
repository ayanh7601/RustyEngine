//! Runs the real binary against the live desktop.
#![cfg(windows)]

use std::process::Command;

#[test]
#[ignore = "requires a live Windows desktop; run with --ignored on Windows"]
fn host_attaches_evaluates_and_exits_cleanly() {
    let out = Command::new(env!("CARGO_BIN_EXE_wallpaper-host"))
        .args(["--run-for-seconds", "3", "--debug"])
        .output()
        .expect("could not start wallpaper-host");
    let log = String::from_utf8_lossy(&out.stdout);
    println!("{log}{}", String::from_utf8_lossy(&out.stderr));

    assert!(out.status.success(), "host exited with {}", out.status);
    assert!(log.contains("attach outcome: Attached"));
    assert!(log.contains("pause decision: paused="));
    assert!(log.contains("exiting after painting"));
}

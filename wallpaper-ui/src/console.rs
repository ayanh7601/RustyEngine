//! Debug console. It runs as its own process, so closing its window never
//! closes the app, and it stays readable if the app crashes.

use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use windows::core::w;
use windows::Win32::System::Console::{AllocConsole, SetConsoleTitleW};

pub fn app_log() -> PathBuf {
    std::env::temp_dir().join("rusty-wallpaper.log")
}

pub(crate) fn spawn(host_log: &Path) -> std::io::Result<Child> {
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    Command::new(std::env::current_exe()?)
        .arg("--console")
        .arg(host_log)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
}

/// Follows both logs until the window is closed.
pub fn run(host_log: &Path) -> std::io::Result<()> {
    unsafe {
        // Fails harmlessly if this process already has a console.
        let _ = AllocConsole();
        let _ = SetConsoleTitleW(w!("RustyWallpaper debug console"));
    }
    let mut out = std::fs::OpenOptions::new().write(true).open("CONOUT$")?;
    // Tag, path, bytes shown, first bytes (they change when a log restarts).
    let mut logs = [
        ("app", app_log(), 0u64, Vec::new()),
        ("wallpaper", host_log.to_path_buf(), 0u64, Vec::new()),
    ];
    loop {
        for (tag, path, shown, head) in &mut logs {
            let Ok(bytes) = std::fs::File::open(&*path).and_then(|mut file| {
                let mut start = Vec::new();
                (&mut file).take(48).read_to_end(&mut start)?;
                if !start.starts_with(head) || file.metadata()?.len() < *shown {
                    *shown = 0;
                }
                *head = start;
                file.seek(SeekFrom::Start(*shown))?;
                let mut rest = Vec::new();
                file.read_to_end(&mut rest)?;
                Ok(rest)
            }) else {
                continue;
            };
            // Only whole lines.
            let Some(end) = bytes.iter().rposition(|&b| b == b'\n') else {
                continue;
            };
            for line in String::from_utf8_lossy(&bytes[..=end]).lines() {
                writeln!(out, "[{tag}] {line}")?;
            }
            *shown += end as u64 + 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

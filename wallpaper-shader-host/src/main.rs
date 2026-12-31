#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Attaches a window to the desktop and renders into it with wgpu, or cycles a
//! GDI color if wgpu is unavailable. Pauses when the primary display is covered.

mod logic;
#[cfg(windows)]
mod win;

use std::process::ExitCode;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{filter::Targets, prelude::*};

/// wgpu is chatty at INFO, so only its warnings and errors get through. Its
/// `log` records, including DX12 swapchain errors, are bridged by `init`.
fn init_logging(debug: bool) {
    let level = if debug {
        LevelFilter::DEBUG
    } else {
        LevelFilter::INFO
    };
    let filter = ["wgpu_core", "wgpu_hal", "naga"]
        .into_iter()
        .fold(Targets::new().with_default(level), |filter, target| {
            filter.with_target(target, LevelFilter::WARN)
        });
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_ansi(false))
        .with(filter)
        .init();
}

fn main() -> ExitCode {
    let args = match logic::Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}\nusage: wallpaper-shader-host [--run-for-seconds N] [--debug] [--no-wgpu] [--scene PATH] [--config PATH] [--app-rules PATH]");
            return ExitCode::from(2);
        }
    };
    init_logging(args.debug);

    #[cfg(windows)]
    let result = win::run(&args);
    #[cfg(not(windows))]
    let result: Result<(), String> = Err(format!(
        "wallpaper-host only runs on Windows (requested duration: {:?})",
        args.run_for
    ));

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

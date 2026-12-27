//! Attaches a window to the desktop and paints a cycling color, pausing when
//! `wallpaper-pause` says the primary display is covered.

mod logic;
#[cfg(windows)]
mod win;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args = match logic::Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}\nusage: wallpaper-host [--run-for-seconds N] [--debug]");
            return ExitCode::from(2);
        }
    };
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(if args.debug {
            tracing::Level::DEBUG
        } else {
            tracing::Level::INFO
        })
        .init();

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

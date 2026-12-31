//! Automatic pausing: settings in, a reason to pause (or not) out.
//! Only `adapter` touches Win32.

#[cfg(windows)]
pub mod adapter;
mod evaluate;
mod monitor;
mod settings;
mod types;

pub use evaluate::evaluate;
pub use monitor::{clear_status, read_status, request_pause, Monitor, USER_PAUSE};
pub use settings::{Algorithm, Rule, Settings};
pub use types::*;

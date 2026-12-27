//! Pause decisions for a live wallpaper: a [`Snapshot`] goes in, a
//! [`PauseDecision`] comes out. Only `adapter` touches Win32.

#[cfg(windows)]
pub mod adapter;
mod evaluate;
mod types;

#[cfg(test)]
mod tests;

pub use evaluate::evaluate;
pub use types::*;

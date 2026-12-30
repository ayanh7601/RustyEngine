//! Pure text helpers for the settings window.
use crate::config::PauseAlgorithm;
use crate::core::Status;

pub fn state_label(status: &Status) -> &'static str {
    match status {
        Status::Stopped => "Stopped",
        Status::Playing { .. } => "Playing",
        Status::Paused { .. } => "Paused",
        Status::GameModeExit => "Game Mode",
        Status::Failed { .. } => "Failed",
    }
}

pub fn algorithm_label(algorithm: PauseAlgorithm) -> &'static str {
    match algorithm {
        PauseAlgorithm::Grid => "Grid",
        PauseAlgorithm::Foreground => "Foreground Process",
        PauseAlgorithm::AllProcess => "All Process",
        PauseAlgorithm::Direct3d => "Direct3D Game Mode",
        PauseAlgorithm::Off => "Off",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_state_and_algorithm() {
        assert_eq!(state_label(&Status::GameModeExit), "Game Mode");
        assert_eq!(algorithm_label(PauseAlgorithm::Off), "Off");
    }
}

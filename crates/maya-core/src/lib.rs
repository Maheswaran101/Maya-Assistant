pub mod config;
pub mod state;

pub use config::{
    AppConfig, ConfigError, GeminiConfig, LanguageConfig, MayaConfig, MemoryConfig,
    ObserverConfig, ResearchConfig, SecurityConfig,
};
pub use state::{MayaState, ParseMayaStateError};

use serde::{Deserialize, Serialize};

/// High-level runtime snapshot shared with the Tauri frontend and future server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeSnapshot {
    pub state: MayaState,
    pub background_active: bool,
    pub paused: bool,
    pub active_language_mode: String,
    pub mascot: String,
    pub global_shortcut: String,
}

impl RuntimeSnapshot {
    pub fn from_config(config: &MayaConfig) -> Self {
        Self {
            state: MayaState::Idle,
            background_active: false,
            paused: false,
            active_language_mode: config.language.mode.clone(),
            mascot: config.app.mascot.clone(),
            global_shortcut: config.app.global_shortcut.clone(),
        }
    }

    pub fn set_state(&mut self, next: MayaState) {
        self.state = next;
    }

    pub fn activate_background(&mut self) {
        self.paused = false;
        self.background_active = true;
        self.state = MayaState::Working;
    }

    pub fn pause(&mut self) {
        self.paused = true;
        self.background_active = false;
        self.state = MayaState::Sleeping;
    }

    pub fn resume(&mut self) {
        self.paused = false;
        self.state = MayaState::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_transitions_match_expected_states() {
        let cfg = MayaConfig::default();
        let mut snap = RuntimeSnapshot::from_config(&cfg);
        assert_eq!(snap.state, MayaState::Idle);
        assert!(!snap.background_active);

        snap.activate_background();
        assert!(snap.background_active);
        assert!(!snap.paused);
        assert_eq!(snap.state, MayaState::Working);

        snap.pause();
        assert!(!snap.background_active);
        assert!(snap.paused);
        assert_eq!(snap.state, MayaState::Sleeping);

        snap.resume();
        assert!(!snap.paused);
        assert_eq!(snap.state, MayaState::Idle);
    }
}

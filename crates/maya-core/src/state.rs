use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Visual and behavioral state of Maya, synchronized directly with the Wobnimo 3D mascot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MayaState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Speaking,
    Working,
    Celebrating,
    Error,
    Sleeping,
}

impl MayaState {
    pub const ALL: [MayaState; 8] = [
        MayaState::Idle,
        MayaState::Listening,
        MayaState::Thinking,
        MayaState::Speaking,
        MayaState::Working,
        MayaState::Celebrating,
        MayaState::Error,
        MayaState::Sleeping,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            MayaState::Idle => "idle",
            MayaState::Listening => "listening",
            MayaState::Thinking => "thinking",
            MayaState::Speaking => "speaking",
            MayaState::Working => "working",
            MayaState::Celebrating => "celebrating",
            MayaState::Error => "error",
            MayaState::Sleeping => "sleeping",
        }
    }

    pub fn is_active_work(self) -> bool {
        matches!(
            self,
            MayaState::Listening | MayaState::Thinking | MayaState::Speaking | MayaState::Working
        )
    }
}

impl fmt::Display for MayaState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("invalid Maya state: '{0}'")]
pub struct ParseMayaStateError(pub String);

impl FromStr for MayaState {
    type Err = ParseMayaStateError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "idle" => Ok(MayaState::Idle),
            "listening" => Ok(MayaState::Listening),
            "thinking" => Ok(MayaState::Thinking),
            "speaking" => Ok(MayaState::Speaking),
            "working" => Ok(MayaState::Working),
            "celebrating" => Ok(MayaState::Celebrating),
            "error" => Ok(MayaState::Error),
            "sleeping" => Ok(MayaState::Sleeping),
            other => Err(ParseMayaStateError(other.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_valid_states_case_insensitively() {
        for state in MayaState::ALL {
            assert_eq!(MayaState::from_str(state.as_str()).unwrap(), state);
            assert_eq!(
                MayaState::from_str(&state.as_str().to_ascii_uppercase()).unwrap(),
                state
            );
        }
    }

    #[test]
    fn rejects_unknown_state() {
        assert!(MayaState::from_str("flying").is_err());
        assert!(MayaState::from_str("").is_err());
    }

    #[test]
    fn serializes_lowercase() {
        let json = serde_json::to_string(&MayaState::Celebrating).unwrap();
        assert_eq!(json, "\"celebrating\"");
    }
}

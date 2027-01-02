pub mod guardrails;

pub use guardrails::{
    detect_dangerous_command, is_allowed_shell_command, is_sensitive_path, redact_secrets,
    sanitize_user_input, validate_research_url, SanitizedInput, MAX_INPUT_CHARS,
};

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Risk classification for any tool or CUA action requested by Gemini.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionRisk {
    /// Safe read-only actions on approved resources (e.g., research lookup, reading an approved file).
    ReadOnly,
    /// Low-impact reversible local actions (e.g., opening a window or focusing an app).
    Low,
    /// Consequential actions that modify files, run commands, send messages, or control OS state.
    Consequential,
    /// Explicitly prohibited actions (e.g., keystroke logging, reading secret/credential files).
    Blocked,
}

/// Decision returned by `SecurityPolicy::evaluate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Allow,
    RequireUserApproval { reason: String },
    Deny { reason: String },
}

/// Thread-safe emergency stop switch for interrupting CUA actions immediately.
#[derive(Debug, Clone, Default)]
pub struct EmergencyStop {
    triggered: Arc<AtomicBool>,
}

impl EmergencyStop {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn trigger(&self) {
        self.triggered.store(true, Ordering::SeqCst);
    }

    pub fn reset(&self) {
        self.triggered.store(false, Ordering::SeqCst);
    }

    pub fn is_triggered(&self) -> bool {
        self.triggered.load(Ordering::SeqCst)
    }
}

/// Central permission policy enforced in Rust before any Gemini tool call executes.
#[derive(Debug, Clone)]
pub struct SecurityPolicy {
    pub require_approval_for_consequential: bool,
    pub cua_enabled: bool,
    approved_folders: Vec<PathBuf>,
    emergency_stop: EmergencyStop,
}

impl SecurityPolicy {
    pub fn new(
        require_approval_for_consequential: bool,
        cua_enabled: bool,
        approved_folders: Vec<PathBuf>,
    ) -> Self {
        Self {
            require_approval_for_consequential,
            cua_enabled,
            approved_folders,
            emergency_stop: EmergencyStop::new(),
        }
    }

    pub fn emergency_stop(&self) -> &EmergencyStop {
        &self.emergency_stop
    }

    pub fn add_approved_folder(&mut self, path: PathBuf) {
        if !self.approved_folders.contains(&path) {
            self.approved_folders.push(path);
        }
    }

    pub fn is_path_approved(&self, candidate: &Path) -> bool {
        self.approved_folders
            .iter()
            .any(|allowed| candidate.starts_with(allowed))
    }

    pub fn evaluate_action(&self, risk: ActionRisk, is_cua_action: bool, label: &str) -> ApprovalDecision {
        if self.emergency_stop.is_triggered() {
            return ApprovalDecision::Deny {
                reason: "Emergency stop is active".to_string(),
            };
        }

        if is_cua_action && !self.cua_enabled {
            return ApprovalDecision::Deny {
                reason: format!("CUA control is disabled; denied '{label}'"),
            };
        }

        match risk {
            ActionRisk::Blocked => ApprovalDecision::Deny {
                reason: format!("Action '{label}' is blocked by Maya security policy"),
            },
            ActionRisk::Consequential if self.require_approval_for_consequential => {
                ApprovalDecision::RequireUserApproval {
                    reason: format!("Confirmation required before running '{label}'"),
                }
            }
            ActionRisk::Consequential | ActionRisk::Low | ActionRisk::ReadOnly => {
                ApprovalDecision::Allow
            }
        }
    }
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self::new(true, false, Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_blocks_cua_and_requires_approval_for_consequential() {
        let policy = SecurityPolicy::default();
        assert_eq!(
            policy.evaluate_action(ActionRisk::ReadOnly, false, "search_arxiv"),
            ApprovalDecision::Allow
        );
        assert!(matches!(
            policy.evaluate_action(ActionRisk::Consequential, false, "delete_file"),
            ApprovalDecision::RequireUserApproval { .. }
        ));
        assert!(matches!(
            policy.evaluate_action(ActionRisk::Low, true, "click_button"),
            ApprovalDecision::Deny { .. }
        ));
        assert!(matches!(
            policy.evaluate_action(ActionRisk::Blocked, false, "keylog"),
            ApprovalDecision::Deny { .. }
        ));
    }

    #[test]
    fn emergency_stop_denies_all_actions_until_reset() {
        let policy = SecurityPolicy::new(true, true, Vec::new());
        assert_eq!(
            policy.evaluate_action(ActionRisk::Low, true, "focus_window"),
            ApprovalDecision::Allow
        );

        policy.emergency_stop().trigger();
        assert!(matches!(
            policy.evaluate_action(ActionRisk::ReadOnly, false, "search_arxiv"),
            ApprovalDecision::Deny { .. }
        ));

        policy.emergency_stop().reset();
        assert_eq!(
            policy.evaluate_action(ActionRisk::Low, true, "focus_window"),
            ApprovalDecision::Allow
        );
    }

    #[test]
    fn approves_only_paths_inside_allowed_folders() {
        let mut policy = SecurityPolicy::default();
        policy.add_approved_folder(PathBuf::from("/projects/maya"));
        assert!(policy.is_path_approved(Path::new("/projects/maya/src/main.rs")));
        assert!(!policy.is_path_approved(Path::new("/etc/passwd")));
        assert!(!policy.is_path_approved(Path::new("/projects/other/file.txt")));
    }
}

pub mod native;

pub use native::NativeCuaDriver;

use maya_security::{detect_dangerous_command, ActionRisk, ApprovalDecision, SecurityPolicy};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Concrete desktop action requested through Maya's host-side CUA adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CuaAction {
    OpenApp { name: String },
    FocusWindow { title_contains: String },
    InspectUiTree,
    GetScreenInfo,
    ClickElement { name: String },
    Click { x: i32, y: i32 },
    TypeText { text: String },
    PressKey { key: String },
    RunShell { command: String },
}

impl CuaAction {
    pub fn risk(&self) -> ActionRisk {
        match self {
            CuaAction::InspectUiTree | CuaAction::GetScreenInfo => ActionRisk::ReadOnly,
            CuaAction::OpenApp { .. }
            | CuaAction::FocusWindow { .. }
            | CuaAction::ClickElement { .. } => ActionRisk::Low,
            CuaAction::Click { .. } | CuaAction::PressKey { .. } => ActionRisk::Low,
            CuaAction::TypeText { .. } => ActionRisk::Consequential,
            CuaAction::RunShell { command } => {
                if detect_dangerous_command(command).is_some() {
                    ActionRisk::Blocked
                } else {
                    ActionRisk::Consequential
                }
            }
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            CuaAction::OpenApp { .. } => "open_app",
            CuaAction::FocusWindow { .. } => "focus_window",
            CuaAction::InspectUiTree => "inspect_ui_tree",
            CuaAction::GetScreenInfo => "get_screen_info",
            CuaAction::ClickElement { .. } => "click_element",
            CuaAction::Click { .. } => "click",
            CuaAction::TypeText { .. } => "type_text",
            CuaAction::PressKey { .. } => "press_key",
            CuaAction::RunShell { .. } => "run_shell",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaResult {
    pub success: bool,
    pub message: String,
}

#[derive(Debug, Error)]
pub enum CuaError {
    #[error("CUA action denied: {0}")]
    Denied(String),
    #[error("CUA action requires user confirmation: {0}")]
    NeedsApproval(String),
    #[error("CUA driver error: {0}")]
    Driver(String),
}

/// Pluggable trait implemented by Maya's host CUA driver (runs on Windows host, never in Linux Docker).
pub trait CuaDriver: Send + Sync {
    fn name(&self) -> &str;
    fn execute(&self, action: &CuaAction) -> Result<CuaResult, CuaError>;
}

/// Safe dry-run driver used for unit tests or dry-run mode.
#[derive(Debug, Default)]
pub struct DryRunCuaDriver;

impl CuaDriver for DryRunCuaDriver {
    fn name(&self) -> &str {
        "dry-run"
    }

    fn execute(&self, action: &CuaAction) -> Result<CuaResult, CuaError> {
        Ok(CuaResult {
            success: true,
            message: format!("Dry-run executed '{}'", action.label()),
        })
    }
}

/// Enforces `SecurityPolicy` and `EmergencyStop` before forwarding actions to any `CuaDriver`.
pub struct GuardedCuaExecutor<D: CuaDriver> {
    driver: D,
}

impl<D: CuaDriver> GuardedCuaExecutor<D> {
    pub fn new(driver: D) -> Self {
        Self { driver }
    }

    pub fn driver_name(&self) -> &str {
        self.driver.name()
    }

    pub fn run(
        &self,
        action: &CuaAction,
        policy: &SecurityPolicy,
        user_approved: bool,
    ) -> Result<CuaResult, CuaError> {
        match policy.evaluate_action(action.risk(), true, action.label()) {
            ApprovalDecision::Allow => self.driver.execute(action),
            ApprovalDecision::RequireUserApproval { reason } => {
                if user_approved {
                    self.driver.execute(action)
                } else {
                    Err(CuaError::NeedsApproval(reason))
                }
            }
            ApprovalDecision::Deny { reason } => Err(CuaError::Denied(reason)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denies_cua_when_disabled_by_default() {
        let exec = GuardedCuaExecutor::new(DryRunCuaDriver);
        let policy = SecurityPolicy::default();
        let err = exec
            .run(
                &CuaAction::OpenApp {
                    name: "notepad".to_string(),
                },
                &policy,
                false,
            )
            .unwrap_err();
        assert!(matches!(err, CuaError::Denied(_)));
    }

    #[test]
    fn requires_approval_for_consequential_and_blocks_dangerous_shell() {
        let exec = GuardedCuaExecutor::new(DryRunCuaDriver);
        let policy = SecurityPolicy::new(true, true, Vec::new());

        let needs = exec
            .run(
                &CuaAction::TypeText {
                    text: "hello".to_string(),
                },
                &policy,
                false,
            )
            .unwrap_err();
        assert!(matches!(needs, CuaError::NeedsApproval(_)));

        let allowed = exec
            .run(
                &CuaAction::TypeText {
                    text: "hello".to_string(),
                },
                &policy,
                true,
            )
            .unwrap();
        assert!(allowed.success);

        let blocked = exec
            .run(
                &CuaAction::RunShell {
                    command: "format c:".to_string(),
                },
                &policy,
                true,
            )
            .unwrap_err();
        assert!(matches!(blocked, CuaError::Denied(_)));
    }
}

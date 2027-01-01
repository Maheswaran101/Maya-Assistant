pub mod sync_queue;

pub use sync_queue::{is_private_window_title, OfflineMemoryQueue, PendingMemory};

use maya_security::{is_sensitive_path, redact_secrets, SecurityPolicy};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkEventKind {
    FileChanged,
    GitCommit,
    BuildError,
    TestFailure,
    TodoAdded,
}

/// Authorized work event ingested by Maya Observer (no screenshots or keystrokes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkEvent {
    pub project: String,
    pub kind: WorkEventKind,
    pub path: Option<String>,
    pub signature: String,
    pub detail: String,
}

/// Evidence-backed observation produced when patterns recur across sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkInsight {
    pub project: String,
    pub title: String,
    pub evidence_count: usize,
    pub evidence: Vec<String>,
    pub suggested_actions: Vec<String>,
}

/// Event-driven, privacy-safe work observer keeping only approved, non-sensitive events.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkObserver {
    events: Vec<WorkEvent>,
}

impl WorkObserver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn load_or_new(path: impl AsRef<Path>) -> Self {
        let target = path.as_ref();
        if target.exists() {
            fs::read_to_string(target)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default()
        } else {
            Self::new()
        }
    }

    pub fn save_json(&self, path: impl AsRef<Path>) -> Result<(), std::io::Error> {
        let target = path.as_ref();
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(target, json)
    }

    /// Records an event only if its path (when present) is approved and non-sensitive.
    pub fn record(&mut self, mut event: WorkEvent, policy: &SecurityPolicy) -> bool {
        if let Some(ref p) = event.path {
            let path = Path::new(p);
            if is_sensitive_path(path) || !policy.is_path_approved(path) {
                return false;
            }
        }
        let (safe_detail, _) = redact_secrets(&event.detail);
        event.detail = safe_detail;
        self.events.push(event);
        // Cap retained event log to the most recent 500 entries to keep memory bounded.
        if self.events.len() > 500 {
            let drain = self.events.len() - 500;
            self.events.drain(0..drain);
        }
        true
    }

    /// Detects recurring build/test failures (`>= min_occurrences`) with traceable evidence.
    pub fn analyze_insights(&self, min_occurrences: usize) -> Vec<WorkInsight> {
        let threshold = min_occurrences.max(2);
        let mut grouped: HashMap<(String, String), Vec<&WorkEvent>> = HashMap::new();

        for event in &self.events {
            if matches!(
                event.kind,
                WorkEventKind::BuildError | WorkEventKind::TestFailure
            ) {
                grouped
                    .entry((event.project.clone(), event.signature.clone()))
                    .or_default()
                    .push(event);
            }
        }

        let mut insights = Vec::new();
        for ((project, signature), group) in grouped {
            if group.len() >= threshold {
                let evidence: Vec<String> = group.iter().take(5).map(|e| e.detail.clone()).collect();
                insights.push(WorkInsight {
                    project,
                    title: format!("Recurring issue detected: {signature}"),
                    evidence_count: group.len(),
                    evidence,
                    suggested_actions: vec![
                        "Inspect the failing step and compare with the last working commit."
                            .to_string(),
                        "Ask Maya to explain the root concept or suggest a minimal fix."
                            .to_string(),
                    ],
                });
            }
        }

        insights
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn rejects_unapproved_and_sensitive_paths() {
        let mut policy = SecurityPolicy::default();
        policy.add_approved_folder(PathBuf::from("/projects/maya"));
        let mut observer = WorkObserver::new();

        assert!(!observer.record(
            WorkEvent {
                project: "maya".to_string(),
                kind: WorkEventKind::FileChanged,
                path: Some("/projects/maya/.env".to_string()),
                signature: "env".to_string(),
                detail: "Changed .env".to_string(),
            },
            &policy,
        ));
        assert!(!observer.record(
            WorkEvent {
                project: "other".to_string(),
                kind: WorkEventKind::FileChanged,
                path: Some("/projects/other/main.rs".to_string()),
                signature: "edit".to_string(),
                detail: "Unapproved folder".to_string(),
            },
            &policy,
        ));
        assert_eq!(observer.event_count(), 0);
    }

    #[test]
    fn detects_recurring_errors_with_evidence() {
        let mut policy = SecurityPolicy::default();
        policy.add_approved_folder(PathBuf::from("/projects/maya"));
        let mut observer = WorkObserver::new();

        for i in 1..=2 {
            assert!(observer.record(
                WorkEvent {
                    project: "maya".to_string(),
                    kind: WorkEventKind::BuildError,
                    path: Some("/projects/maya/src/lib.rs".to_string()),
                    signature: "borrow_checker_error".to_string(),
                    detail: format!("Build #{i} failed with E0502"),
                },
                &policy,
            ));
        }

        let insights = observer.analyze_insights(2);
        assert_eq!(insights.len(), 1);
        assert_eq!(insights[0].evidence_count, 2);
        assert!(insights[0].title.contains("borrow_checker_error"));
    }
}

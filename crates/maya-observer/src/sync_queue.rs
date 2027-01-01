use maya_security::redact_secrets;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

const MAX_PENDING_ITEMS: usize = 1000;

/// Single local observation waiting to be synced to Hindsight once Gemini/Docker is online.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingMemory {
    pub category: String,
    pub content: String,
    pub source: String,
    pub created_unix_secs: u64,
}

/// Durable local queue for offline-first monitoring (inspired by LightMem/HandyMem).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OfflineMemoryQueue {
    items: Vec<PendingMemory>,
}

impl OfflineMemoryQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn enqueue(&mut self, category: &str, content: &str, source: &str, created_unix_secs: u64) {
        let (safe_content, _) = redact_secrets(content.trim());
        if safe_content.is_empty() {
            return;
        }
        self.items.push(PendingMemory {
            category: category.to_string(),
            content: safe_content,
            source: source.to_string(),
            created_unix_secs,
        });
        if self.items.len() > MAX_PENDING_ITEMS {
            let drain = self.items.len() - MAX_PENDING_ITEMS;
            self.items.drain(0..drain);
        }
    }

    pub fn drain_batch(&mut self, max_items: usize) -> Vec<PendingMemory> {
        let count = max_items.min(self.items.len());
        self.items.drain(0..count).collect()
    }

    pub fn requeue_front(&mut self, mut failed: Vec<PendingMemory>) {
        failed.append(&mut self.items);
        self.items = failed;
        if self.items.len() > MAX_PENDING_ITEMS {
            self.items.truncate(MAX_PENDING_ITEMS);
        }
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
}

/// Filters out private browsing, password managers, and credential windows before recording titles.
pub fn is_private_window_title(title: &str) -> bool {
    let lower = title.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    const BLOCKED_TERMS: &[&str] = &[
        "inprivate",
        "incognito",
        "private browsing",
        "bitwarden",
        "1password",
        "keepass",
        "lastpass",
        "dashlane",
        "credential",
        "password",
        "passkey",
        "otp",
        "sign in -",
        "netbanking",
    ];
    BLOCKED_TERMS.iter().any(|t| lower.contains(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_secrets_and_drains_in_fifo_order() {
        let mut q = OfflineMemoryQueue::new();
        q.enqueue(
            "projects",
            "Edited lib.rs with key AIzaSyFAKEKEY1234567890ABCDEFGHIJKLMN",
            "observer",
            100,
        );
        q.enqueue("research", "Tab: arXiv LightMem paper", "window", 101);
        assert_eq!(q.len(), 2);

        let batch = q.drain_batch(1);
        assert_eq!(batch.len(), 1);
        assert!(batch[0].content.contains("[REDACTED_SECRET]"));
        assert!(!batch[0].content.contains("AIzaSyFAKEKEY"));
        assert_eq!(q.len(), 1);

        q.requeue_front(batch);
        assert_eq!(q.len(), 2);
        assert_eq!(q.items[0].category, "projects");
    }

    #[test]
    fn filters_private_and_password_window_titles() {
        assert!(is_private_window_title(""));
        assert!(is_private_window_title("YouTube - Incognito - Chrome"));
        assert!(is_private_window_title("Bitwarden Vault"));
        assert!(is_private_window_title("Sign in - Google Accounts"));
        assert!(!is_private_window_title("main.rs - Maya-Assistant - Visual Studio Code"));
        assert!(!is_private_window_title("LightMem - arXiv - Chrome"));
    }
}

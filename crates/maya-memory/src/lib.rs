use maya_security::redact_secrets;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use thiserror::Error;

/// The 6 separate long-term memory banks maintained in Hindsight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryCategory {
    Profile,
    Projects,
    Knowledge,
    Struggles,
    Research,
    Insights,
}

impl MemoryCategory {
    pub const ALL: [MemoryCategory; 6] = [
        MemoryCategory::Profile,
        MemoryCategory::Projects,
        MemoryCategory::Knowledge,
        MemoryCategory::Struggles,
        MemoryCategory::Research,
        MemoryCategory::Insights,
    ];

    pub fn bank_id(self) -> &'static str {
        match self {
            MemoryCategory::Profile => "maya-profile",
            MemoryCategory::Projects => "maya-projects",
            MemoryCategory::Knowledge => "maya-knowledge",
            MemoryCategory::Struggles => "maya-struggles",
            MemoryCategory::Research => "maya-research",
            MemoryCategory::Insights => "maya-insights",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            MemoryCategory::Profile => "Maya Profile",
            MemoryCategory::Projects => "Maya Projects",
            MemoryCategory::Knowledge => "Maya Knowledge",
            MemoryCategory::Struggles => "Maya Struggles",
            MemoryCategory::Research => "Maya Research",
            MemoryCategory::Insights => "Maya Insights",
        }
    }

    pub fn mission(self) -> &'static str {
        match self {
            MemoryCategory::Profile => "Store Mahes's technical interests, language preferences (English, Tamil, Tanglish), and working style.",
            MemoryCategory::Projects => "Store project architecture, goals, code/window activity summaries, and decisions.",
            MemoryCategory::Knowledge => "Store technical concepts learned and clear explanations.",
            MemoryCategory::Struggles => "Store recurring errors, blockers, and technical difficulties with evidence.",
            MemoryCategory::Research => "Store AI/ML papers, models, GitHub repositories, and discoveries.",
            MemoryCategory::Insights => "Store evidence-based patterns, learning recommendations, and proactive suggestions.",
        }
    }
}

/// Memory record stored or recalled from Hindsight.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub category: MemoryCategory,
    pub content: String,
    pub source: String,
}

#[derive(Debug, Error)]
pub enum MemoryError {
    #[error("HTTP error communicating with Hindsight: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Hindsight returned status {status}: {body}")]
    Api { status: u16, body: String },
}

/// Async HTTP client for a locally hosted Hindsight memory server (Docker).
#[derive(Debug, Clone)]
pub struct HindsightClient {
    http: reqwest::Client,
    base_url: String,
}

impl HindsightClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Checks whether the Hindsight Docker container is running and reachable.
    pub async fn health_check(&self) -> bool {
        let url = format!("{}/health", self.base_url);
        match self.http.get(url).send().await {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    /// Creates or updates a single Hindsight memory bank (`PUT /v1/default/banks/{bank_id}`).
    pub async fn ensure_bank(&self, category: MemoryCategory) -> Result<(), MemoryError> {
        let url = format!("{}/v1/default/banks/{}", self.base_url, category.bank_id());
        let body = json!({
            "name": category.display_name(),
            "mission": category.mission()
        });
        let resp = self.http.put(url).json(&body).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(MemoryError::Api {
                status: status.as_u16(),
                body: err_body,
            });
        }
        Ok(())
    }

    /// Ensures all 6 Maya memory banks exist in Hindsight. Returns count created/verified.
    pub async fn ensure_all_banks(&self) -> usize {
        let mut ok_count = 0usize;
        for category in MemoryCategory::ALL {
            if self.ensure_bank(category).await.is_ok() {
                ok_count += 1;
            }
        }
        ok_count
    }

    /// Builds a secret-redacted Hindsight retain payload.
    pub fn build_retain_payload(record: &MemoryRecord) -> Value {
        let (safe_content, _) = redact_secrets(&record.content);
        json!({
            "items": [{
                "content": safe_content,
                "context": record.source,
                "tags": [record.category.bank_id()]
            }]
        })
    }

    pub async fn retain(&self, record: &MemoryRecord) -> Result<(), MemoryError> {
        let url = format!(
            "{}/v1/default/banks/{}/memories",
            self.base_url,
            record.category.bank_id()
        );
        let body = Self::build_retain_payload(record);
        let resp = self.http.post(url).json(&body).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(MemoryError::Api {
                status: status.as_u16(),
                body: err_body,
            });
        }
        Ok(())
    }

    pub async fn recall(
        &self,
        category: MemoryCategory,
        query: &str,
        limit: usize,
    ) -> Result<Vec<String>, MemoryError> {
        let (safe_query, _) = redact_secrets(query);
        let url = format!(
            "{}/v1/default/banks/{}/memories/recall",
            self.base_url,
            category.bank_id()
        );
        let body = json!({
            "query": safe_query,
            "max_tokens": limit.clamp(1, 20) * 128
        });
        let resp = self.http.post(url).json(&body).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(MemoryError::Api {
                status: status.as_u16(),
                body: err_body,
            });
        }

        let raw: Value = resp.json().await?;
        let items = raw
            .get("results")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .take(limit)
                    .filter_map(|item| item.get("text").and_then(|t| t.as_str()).map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    /// Deletes all memories in a specific Hindsight bank (user privacy control).
    pub async fn clear_bank(&self, category: MemoryCategory) -> Result<(), MemoryError> {
        let url = format!(
            "{}/v1/default/banks/{}/memories",
            self.base_url,
            category.bank_id()
        );
        let resp = self.http.delete(url).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(MemoryError::Api {
                status: status.as_u16(),
                body: err_body,
            });
        }
        Ok(())
    }

    /// Recalls relevant memories across core banks in parallel with a tight timeout
    /// so memory lookup never delays chat or Gemini Live startup.
    pub async fn recall_context_block(&self, query: &str, per_bank: usize) -> String {
        let lookup = async {
            let (r1, r2, r3, r4) = tokio::join!(
                self.recall(MemoryCategory::Projects, query, per_bank),
                self.recall(MemoryCategory::Struggles, query, per_bank),
                self.recall(MemoryCategory::Knowledge, query, per_bank),
                self.recall(MemoryCategory::Research, query, per_bank),
            );
            let pairs = [
                (MemoryCategory::Projects, r1),
                (MemoryCategory::Struggles, r2),
                (MemoryCategory::Knowledge, r3),
                (MemoryCategory::Research, r4),
            ];
            let mut lines = Vec::new();
            for (bank, res) in pairs {
                if let Ok(items) = res {
                    for item in items {
                        let trimmed = item.trim();
                        if !trimmed.is_empty() {
                            lines.push(format!("[{}] {}", bank.bank_id(), trimmed));
                        }
                    }
                }
            }
            lines
        };

        let lines = tokio::time::timeout(Duration::from_millis(700), lookup)
            .await
            .unwrap_or_default();
        if lines.is_empty() {
            String::new()
        } else {
            format!(
                "Relevant long-term memories from previous sessions:\n{}\n",
                lines.join("\n")
            )
        }
    }
}

/// Filters out trivial one-word greetings so long-term memory stays high signal.
pub fn should_retain_conversation(user_text: &str, reply_text: &str) -> bool {
    let u = user_text.trim();
    let r = reply_text.trim();
    if u.chars().count() < 12 || r.is_empty() {
        return false;
    }
    !matches!(
        u.to_ascii_lowercase().as_str(),
        "hi" | "hello" | "hey" | "ok" | "okay" | "thanks" | "thank you" | "bye" | "test"
    )
}

/// Classifies a conversation turn into the most appropriate Hindsight memory bank.
pub fn classify_memory_category(text: &str) -> MemoryCategory {
    let lower = text.to_ascii_lowercase();
    let struggle_terms = [
        "error",
        "bug",
        "fail",
        "failing",
        "stuck",
        "struggle",
        "crash",
        "oom",
        "memory",
        "exception",
        "panic",
        "puriyala",
        "thappu",
        "not working",
    ];
    if struggle_terms.iter().any(|t| lower.contains(t)) {
        return MemoryCategory::Struggles;
    }

    let research_terms = [
        "paper",
        "arxiv",
        "benchmark",
        "model",
        "huggingface",
        "transformer",
        "attention",
        "llm",
        "research",
        "inference",
    ];
    if research_terms.iter().any(|t| lower.contains(t)) {
        return MemoryCategory::Research;
    }

    let project_terms = [
        "architecture",
        "decision",
        "repo",
        "crate",
        "docker",
        "tauri",
        "roadmap",
        "phase",
        "build",
        "deploy",
        "project",
    ];
    if project_terms.iter().any(|t| lower.contains(t)) {
        return MemoryCategory::Projects;
    }

    MemoryCategory::Knowledge
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_all_six_unique_bank_ids() {
        let ids: Vec<&str> = MemoryCategory::ALL.iter().map(|c| c.bank_id()).collect();
        assert_eq!(ids.len(), 6);
        assert!(ids.contains(&"maya-struggles"));
        assert!(ids.contains(&"maya-research"));
    }

    #[test]
    fn retain_payload_redacts_secrets_before_storage() {
        let secret = "AIzaSyFAKEKEY1234567890ABCDEFGHIJKLMN";
        let payload = HindsightClient::build_retain_payload(&MemoryRecord {
            category: MemoryCategory::Projects,
            content: format!("Using key {secret}"),
            source: "chat".to_string(),
        });
        let text = payload["items"][0]["content"].as_str().unwrap();
        assert!(!text.contains(secret));
        assert!(text.contains("[REDACTED_SECRET]"));
    }

    #[test]
    fn classifies_struggles_research_projects_and_knowledge() {
        assert_eq!(
            classify_memory_category("My GPU training run keeps failing with OOM error"),
            MemoryCategory::Struggles
        );
        assert_eq!(
            classify_memory_category("Found a new arXiv paper on transformer attention"),
            MemoryCategory::Research
        );
        assert_eq!(
            classify_memory_category("Architecture decision: use Tauri and Docker"),
            MemoryCategory::Projects
        );
        assert_eq!(
            classify_memory_category("Gradient descent updates parameters iteratively"),
            MemoryCategory::Knowledge
        );
    }

    #[test]
    fn skips_trivial_messages_for_retention() {
        assert!(!should_retain_conversation("hi", "Hello Mahes!"));
        assert!(should_retain_conversation(
            "Explain attention mechanisms in transformers",
            "Attention weighs token relevance."
        ));
    }

    #[tokio::test]
    async fn health_check_returns_false_when_server_not_running() {
        let client = HindsightClient::new("http://127.0.0.1:29999");
        assert!(!client.health_check().await);
        assert!(client.recall_context_block("maya", 2).await.is_empty());
    }
}

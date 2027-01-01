use maya_security::validate_research_url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use thiserror::Error;

/// Evidence category so Maya never confuses a popular repo with peer-reviewed science.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    Preprint,
    Repository,
}

impl EvidenceKind {
    pub fn label(self) -> &'static str {
        match self {
            EvidenceKind::Preprint => "Preprint (arXiv)",
            EvidenceKind::Repository => "Open-Source Repo (GitHub)",
        }
    }
}

/// Single research discovery returned by arXiv or GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchItem {
    pub title: String,
    pub summary: String,
    pub url: String,
    pub source: String,
    pub evidence: EvidenceKind,
    pub published_or_updated: Option<String>,
}

/// Combined fast briefing produced by [`ResearchEngine::quick_briefing`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchBriefing {
    pub topic: String,
    pub items: Vec<ResearchItem>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Error)]
pub enum ResearchError {
    #[error("invalid research URL: {0}")]
    InvalidUrl(String),
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
}

/// Fast, timeout-bounded AI/ML research engine.
#[derive(Debug, Clone)]
pub struct ResearchEngine {
    http: reqwest::Client,
    timeout: Duration,
    max_per_source: usize,
}

impl ResearchEngine {
    pub fn new(timeout_secs: u64, max_per_source: usize) -> Self {
        let timeout = Duration::from_secs(timeout_secs.clamp(2, 20));
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .user_agent("MayaAssistant/0.1 (Research Engine)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            http,
            timeout,
            max_per_source: max_per_source.clamp(1, 10),
        }
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Runs arXiv + GitHub discovery concurrently within the configured timeout.
    pub async fn quick_briefing(&self, topic: &str) -> ResearchBriefing {
        let clean_topic = topic.trim();
        let (arxiv_res, github_res) = tokio::join!(
            self.search_arxiv(clean_topic),
            self.search_github(clean_topic),
        );

        let mut items = Vec::new();
        let mut warnings = Vec::new();

        match arxiv_res {
            Ok(mut found) => items.append(&mut found),
            Err(err) => warnings.push(format!("arXiv unavailable: {err}")),
        }
        match github_res {
            Ok(mut found) => items.append(&mut found),
            Err(err) => warnings.push(format!("GitHub unavailable: {err}")),
        }

        ResearchBriefing {
            topic: clean_topic.to_string(),
            items,
            warnings,
        }
    }

    pub async fn search_arxiv(&self, query: &str) -> Result<Vec<ResearchItem>, ResearchError> {
        let encoded = url_encode(query);
        let url = format!(
            "https://export.arxiv.org/api/query?search_query=all:{encoded}&sortBy=submittedDate&sortOrder=descending&max_results={}",
            self.max_per_source
        );
        validate_research_url(&url).map_err(ResearchError::InvalidUrl)?;

        let xml = self.http.get(&url).send().await?.text().await?;
        Ok(parse_arxiv_atom(&xml, self.max_per_source))
    }

    pub async fn search_github(&self, query: &str) -> Result<Vec<ResearchItem>, ResearchError> {
        let encoded = url_encode(query);
        let url = format!(
            "https://api.github.com/search/repositories?q={encoded}&sort=updated&order=desc&per_page={}",
            self.max_per_source
        );
        validate_research_url(&url).map_err(ResearchError::InvalidUrl)?;

        let json: Value = self.http.get(&url).send().await?.json().await?;
        Ok(parse_github_repos(&json, self.max_per_source))
    }
}

impl Default for ResearchEngine {
    fn default() -> Self {
        // Fast defaults: 6s timeout, 3 items per source (max 6 total).
        Self::new(6, 3)
    }
}

/// Formats a briefing as concise text context suitable for Gemini synthesis.
pub fn format_briefing_context(briefing: &ResearchBriefing) -> String {
    if briefing.items.is_empty() {
        return format!("No live research results found for '{}'.", briefing.topic);
    }

    let mut lines = vec![format!("Live research results for '{}':", briefing.topic)];
    for (idx, item) in briefing.items.iter().enumerate() {
        lines.push(format!(
            "{}. [{}] {} — {} ({})",
            idx + 1,
            item.evidence.label(),
            item.title,
            item.summary,
            item.url
        ));
    }
    lines.join("\n")
}

/// Minimal dependency-free Atom XML parser for arXiv search responses.
pub fn parse_arxiv_atom(xml: &str, max_items: usize) -> Vec<ResearchItem> {
    let mut items = Vec::new();
    let mut cursor = xml;

    while items.len() < max_items {
        let Some(entry_start) = cursor.find("<entry>") else {
            break;
        };
        let after_start = &cursor[entry_start + "<entry>".len()..];
        let Some(entry_end) = after_start.find("</entry>") else {
            break;
        };
        let entry = &after_start[..entry_end];
        cursor = &after_start[entry_end + "</entry>".len()..];

        let title = extract_tag(entry, "title").unwrap_or_default();
        let url = extract_tag(entry, "id").unwrap_or_default();
        let summary = truncate_chars(&extract_tag(entry, "summary").unwrap_or_default(), 220);
        let published = extract_tag(entry, "published");

        if !title.is_empty() && validate_research_url(&url).is_ok() {
            items.push(ResearchItem {
                title,
                summary,
                url,
                source: "arXiv".to_string(),
                evidence: EvidenceKind::Preprint,
                published_or_updated: published,
            });
        }
    }

    items
}

/// Parses GitHub repository search JSON into normalized `ResearchItem`s.
pub fn parse_github_repos(raw: &Value, max_items: usize) -> Vec<ResearchItem> {
    let mut items = Vec::new();
    let Some(arr) = raw.get("items").and_then(|v| v.as_array()) else {
        return items;
    };

    for repo in arr.iter().take(max_items) {
        let title = repo
            .get("full_name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let url = repo
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let summary = truncate_chars(
            repo.get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("No description provided."),
            220,
        );
        let updated = repo
            .get("updated_at")
            .and_then(|v| v.as_str())
            .map(String::from);

        if !title.is_empty() && validate_research_url(&url).is_ok() {
            items.push(ResearchItem {
                title,
                summary,
                url,
                source: "GitHub".to_string(),
                evidence: EvidenceKind::Repository,
                published_or_updated: updated,
            });
        }
    }

    items
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(normalize_ws(&xml[start..end]))
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_arxiv_atom_entries() {
        let xml = r#"
        <feed>
          <entry>
            <id>https://arxiv.org/abs/2601.00001v1</id>
            <published>2026-01-01T00:00:00Z</published>
            <title>Efficient Attention
              Methods</title>
            <summary>A fast linear-time attention mechanism for CPU inference.</summary>
          </entry>
        </feed>"#;

        let items = parse_arxiv_atom(xml, 3);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Efficient Attention Methods");
        assert_eq!(items[0].evidence, EvidenceKind::Preprint);
        assert_eq!(items[0].source, "arXiv");
    }

    #[test]
    fn parses_github_repos_and_blocks_private_urls() {
        let raw = json!({
            "items": [
                {
                    "full_name": "Pouryaak/wobnimo",
                    "html_url": "https://github.com/Pouryaak/wobnimo",
                    "description": "Ten living 3D mascots on a ~25 KB engine.",
                    "updated_at": "2026-12-30T00:00:00Z"
                },
                {
                    "full_name": "bad/local",
                    "html_url": "http://127.0.0.1:9999/secret",
                    "description": "Should be blocked by SSRF check"
                }
            ]
        });

        let items = parse_github_repos(&raw, 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Pouryaak/wobnimo");
        assert_eq!(items[0].evidence, EvidenceKind::Repository);
    }

    #[test]
    fn formats_briefing_context_with_evidence_labels() {
        let briefing = ResearchBriefing {
            topic: "transformers".to_string(),
            items: vec![ResearchItem {
                title: "Fast Attention".to_string(),
                summary: "Low memory attention.".to_string(),
                url: "https://arxiv.org/abs/2601.00001".to_string(),
                source: "arXiv".to_string(),
                evidence: EvidenceKind::Preprint,
                published_or_updated: None,
            }],
            warnings: Vec::new(),
        };
        let text = format_briefing_context(&briefing);
        assert!(text.contains("Preprint (arXiv)"));
        assert!(text.contains("Fast Attention"));
    }
}

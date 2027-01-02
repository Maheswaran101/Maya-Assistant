pub mod types;

pub use types::{
    ChatMessage, ChatRole, FunctionCall, FunctionDeclaration, GeminiResponse, GeminiStatus,
    GenerateOptions, GroundingSource,
};

use serde_json::{json, Value};
use std::env;
use std::time::Duration;
use thiserror::Error;

const DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
const DEFAULT_HTTP_TIMEOUT: Duration = Duration::from_secs(60);

fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(DEFAULT_HTTP_TIMEOUT)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

#[derive(Debug, Error)]
pub enum GeminiError {
    #[error("missing Gemini API key: set environment variable '{env_var}' in .env")]
    MissingApiKey { env_var: String },
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Gemini API error ({status}): {body}")]
    Api { status: u16, body: String },
    #[error("unexpected Gemini response shape: {0}")]
    Parse(String),
}

/// Lightweight async client for the Gemini REST API (kept strictly in the Rust backend).
#[derive(Debug, Clone)]
pub struct GeminiClient {
    http: reqwest::Client,
    base_url: String,
    model: String,
    api_key_env: String,
    api_key: Option<String>,
}

impl GeminiClient {
    pub fn from_env(model: impl Into<String>, api_key_env: impl Into<String>) -> Self {
        let env_name = api_key_env.into();
        let model_name = env::var("MAYA_GEMINI_TEXT_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| model.into());
        let key = env::var(&env_name)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty() && v != "your_gemini_api_key_here");

        Self {
            http: build_http_client(),
            base_url: DEFAULT_BASE_URL.to_string(),
            model: model_name,
            api_key_env: env_name,
            api_key: key,
        }
    }

    pub fn with_api_key(model: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            http: build_http_client(),
            base_url: DEFAULT_BASE_URL.to_string(),
            model: model.into(),
            api_key_env: "GEMINI_API_KEY".to_string(),
            api_key: Some(api_key.into()),
        }
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn has_api_key(&self) -> bool {
        self.api_key.is_some()
    }

    /// Returns the API key strictly for Rust backend callers (never expose to frontend IPC).
    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    pub fn status(&self, live_model: impl Into<String>) -> GeminiStatus {
        GeminiStatus {
            api_key_configured: self.has_api_key(),
            text_model: self.model.clone(),
            live_model: live_model.into(),
        }
    }

    pub fn build_request_body(messages: &[ChatMessage], options: &GenerateOptions) -> Value {
        let contents: Vec<Value> = messages
            .iter()
            .map(|m| {
                json!({
                    "role": m.role,
                    "parts": [{ "text": m.text }]
                })
            })
            .collect();

        let mut body = json!({ "contents": contents });

        if let Some(system) = options.system_instruction.as_deref() {
            if !system.trim().is_empty() {
                body["systemInstruction"] = json!({
                    "parts": [{ "text": system }]
                });
            }
        }

        let mut tools = Vec::new();
        if options.use_search_grounding {
            tools.push(json!({ "googleSearch": {} }));
        }
        if !options.function_declarations.is_empty() {
            tools.push(json!({
                "functionDeclarations": options.function_declarations
            }));
        }
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }

        if let Some(temp) = options.temperature {
            body["generationConfig"] = json!({ "temperature": temp });
        }

        body
    }

    pub fn parse_response_json(raw: &Value) -> Result<GeminiResponse, GeminiError> {
        let candidate = raw
            .get("candidates")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .ok_or_else(|| {
                if let Some(reason) = raw
                    .get("promptFeedback")
                    .and_then(|pf| pf.get("blockReason"))
                    .and_then(|r| r.as_str())
                {
                    GeminiError::Parse(format!(
                        "missing candidates[0] (promptFeedback.blockReason: {reason})"
                    ))
                } else if let Some(finish) = raw.get("finishReason").and_then(|r| r.as_str()) {
                    GeminiError::Parse(format!("missing candidates[0] (finishReason: {finish})"))
                } else {
                    GeminiError::Parse("missing candidates[0]".to_string())
                }
            })?;

        let mut text_parts = Vec::new();
        let mut function_calls = Vec::new();

        if let Some(parts) = candidate
            .get("content")
            .and_then(|c| c.get("parts"))
            .and_then(|p| p.as_array())
        {
            for part in parts {
                if let Some(text) = part.get("text").and_then(|t| t.as_str()) {
                    text_parts.push(text);
                }
                if let Some(fc) = part.get("functionCall") {
                    if let Some(name) = fc.get("name").and_then(|n| n.as_str()) {
                        function_calls.push(FunctionCall {
                            name: name.to_string(),
                            args: fc.get("args").cloned().unwrap_or(Value::Null),
                        });
                    }
                }
            }
        }

        let mut grounding_sources = Vec::new();
        if let Some(chunks) = candidate
            .get("groundingMetadata")
            .and_then(|g| g.get("groundingChunks"))
            .and_then(|c| c.as_array())
        {
            for chunk in chunks {
                if let Some(web) = chunk.get("web") {
                    if let Some(uri) = web.get("uri").and_then(|u| u.as_str()) {
                        let title = web
                            .get("title")
                            .and_then(|t| t.as_str())
                            .unwrap_or(uri)
                            .to_string();
                        grounding_sources.push(GroundingSource {
                            title,
                            uri: uri.to_string(),
                        });
                    }
                }
            }
        }

        Ok(GeminiResponse {
            text: text_parts.join(""),
            function_calls,
            grounding_sources,
        })
    }

    pub async fn generate(
        &self,
        messages: &[ChatMessage],
        options: &GenerateOptions,
    ) -> Result<GeminiResponse, GeminiError> {
        let api_key = self
            .api_key
            .as_deref()
            .ok_or_else(|| GeminiError::MissingApiKey {
                env_var: self.api_key_env.clone(),
            })?;

        let url = format!("{}/models/{}:generateContent", self.base_url, self.model);
        let body = Self::build_request_body(messages, options);

        let resp = self
            .http
            .post(&url)
            .header("x-goog-api-key", api_key)
            .json(&body)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(GeminiError::Api {
                status: status.as_u16(),
                body: err_body,
            });
        }

        let raw: Value = resp.json().await?;
        Self::parse_response_json(&raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_request_with_system_instruction_search_and_tools() {
        let messages = vec![ChatMessage::user("Explain attention in Tanglish")];
        let options = GenerateOptions {
            system_instruction: Some("Respond in Tanglish.".to_string()),
            use_search_grounding: true,
            function_declarations: vec![FunctionDeclaration {
                name: "search_arxiv".to_string(),
                description: "Search arXiv papers".to_string(),
                parameters: json!({
                    "type": "OBJECT",
                    "properties": { "query": { "type": "STRING" } },
                    "required": ["query"]
                }),
            }],
            temperature: Some(0.4),
        };

        let body = GeminiClient::build_request_body(&messages, &options);
        assert_eq!(body["contents"][0]["role"], "user");
        assert_eq!(
            body["systemInstruction"]["parts"][0]["text"],
            "Respond in Tanglish."
        );
        assert!(body["tools"].as_array().unwrap().len() == 2);
        assert!(body["tools"][0].get("googleSearch").is_some());
        assert_eq!(
            body["tools"][1]["functionDeclarations"][0]["name"],
            "search_arxiv"
        );
        assert!(body["generationConfig"]["temperature"].as_f64().is_some());
    }

    #[test]
    fn parses_text_function_calls_and_grounding_sources() {
        let raw = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "text": "Attention mechanism " },
                        { "text": "weighs token relevance." },
                        {
                            "functionCall": {
                                "name": "inspect_project",
                                "args": { "path": "src/main.rs" }
                            }
                        }
                    ]
                },
                "groundingMetadata": {
                    "groundingChunks": [{
                        "web": {
                            "title": "Attention Is All You Need",
                            "uri": "https://arxiv.org/abs/1706.03762"
                        }
                    }]
                }
            }]
        });

        let parsed = GeminiClient::parse_response_json(&raw).unwrap();
        assert_eq!(parsed.text, "Attention mechanism weighs token relevance.");
        assert_eq!(parsed.function_calls.len(), 1);
        assert_eq!(parsed.function_calls[0].name, "inspect_project");
        assert_eq!(parsed.grounding_sources.len(), 1);
        assert_eq!(parsed.grounding_sources[0].title, "Attention Is All You Need");
    }

    #[test]
    fn treats_placeholder_key_as_missing() {
        let client = GeminiClient::with_api_key("gemini-2.5-flash", "");
        assert!(!client.status("gemini-live-1").text_model.is_empty());

        std::env::set_var("MAYA_TEST_PLACEHOLDER_KEY", "your_gemini_api_key_here");
        let from_env = GeminiClient::from_env("gemini-2.5-flash", "MAYA_TEST_PLACEHOLDER_KEY");
        std::env::remove_var("MAYA_TEST_PLACEHOLDER_KEY");
        assert!(!from_env.has_api_key());
    }

    #[tokio::test]
    async fn generate_returns_missing_api_key_error_without_network() {
        let client = GeminiClient::from_env("gemini-2.5-flash", "MAYA_DEFINITELY_UNSET_KEY");
        let err = client
            .generate(&[ChatMessage::user("hi")], &GenerateOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(err, GeminiError::MissingApiKey { .. }));
    }

    #[test]
    fn parse_response_surfaces_prompt_feedback_block_reason() {
        let raw = json!({
            "promptFeedback": {
                "blockReason": "SAFETY"
            }
        });
        let err = GeminiClient::parse_response_json(&raw).unwrap_err();
        assert!(
            err.to_string().contains("SAFETY"),
            "unexpected error: {err}"
        );
    }
}

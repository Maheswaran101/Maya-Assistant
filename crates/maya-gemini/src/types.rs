use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Conversation role for Gemini multi-turn chat history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    User,
    Model,
}

/// Single text turn in a Maya conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub text: String,
}

impl ChatMessage {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            text: text.into(),
        }
    }

    pub fn model(text: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Model,
            text: text.into(),
        }
    }
}

/// Tool declaration sent to Gemini for function calling (e.g., future CUA/research tools).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FunctionDeclaration {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Function call requested by Gemini inside a model response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    #[serde(default)]
    pub args: Value,
}

/// Web source returned when Google Search grounding is enabled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroundingSource {
    pub title: String,
    pub uri: String,
}

/// Normalized response from Gemini `generateContent`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GeminiResponse {
    pub text: String,
    pub function_calls: Vec<FunctionCall>,
    pub grounding_sources: Vec<GroundingSource>,
}

/// Options for a single Gemini generation call.
#[derive(Debug, Clone, Default)]
pub struct GenerateOptions {
    pub system_instruction: Option<String>,
    pub use_search_grounding: bool,
    pub function_declarations: Vec<FunctionDeclaration>,
    pub temperature: Option<f32>,
}

/// Non-secret status snapshot safe to return to the Tauri frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeminiStatus {
    pub api_key_configured: bool,
    pub text_model: String,
    pub live_model: String,
}

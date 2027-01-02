use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse TOML config: {0}")]
    Parse(#[from] toml::de::Error),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MayaConfig {
    #[serde(default)]
    pub app: AppConfig,
    #[serde(default)]
    pub gemini: GeminiConfig,
    #[serde(default)]
    pub language: LanguageConfig,
    #[serde(default)]
    pub memory: MemoryConfig,
    #[serde(default)]
    pub observer: ObserverConfig,
    #[serde(default)]
    pub research: ResearchConfig,
    #[serde(default)]
    pub security: SecurityConfig,
}

impl MayaConfig {
    pub fn from_toml_str(content: &str) -> Result<Self, ConfigError> {
        Ok(toml::from_str(content)?)
    }

    pub fn load_from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let p = path.as_ref();
        let content = fs::read_to_string(p).map_err(|source| ConfigError::Io {
            path: p.display().to_string(),
            source,
        })?;
        Self::from_toml_str(&content)
    }

    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        let p = path.as_ref();
        if p.exists() {
            match Self::load_from_file(p) {
                Ok(cfg) => cfg,
                Err(err) => {
                    eprintln!(
                        "[maya-core] WARNING: failed to load config '{}': {err}; using defaults",
                        p.display()
                    );
                    Self::default()
                }
            }
        } else {
            Self::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default = "default_mascot")]
    pub mascot: String,
    #[serde(default = "default_shortcut")]
    pub global_shortcut: String,
    #[serde(default = "default_fallback_shortcut")]
    pub fallback_shortcut: String,
    #[serde(default = "default_stop_shortcut")]
    pub emergency_stop_shortcut: String,
    #[serde(default = "default_startup_dialogues")]
    pub startup_dialogues: Vec<String>,
}

fn default_startup_dialogues() -> Vec<String> {
    vec![
        "Naan oru thadava sonna, nooru thadava sonna maadhiri!".to_string(),
        "En vazhi, thani vazhi!".to_string(),
        "I am waiting!".to_string(),
        "Oru katha sollattuma sir?".to_string(),
        "Vaazhkkai oru vattam da!".to_string(),
        "Nammala mudiyadha vishayam onnum illa!".to_string(),
        "Chumma adhirudhulla!".to_string(),
        "Kadavul irukkaan Kumaru!".to_string(),
        "Vandha vettuvom, ponadhapatti kavalai illa!".to_string(),
        "Singam eppovum thaniya thaan varum!".to_string(),
        "Enaku thaa Maya irukaala!".to_string(),
    ]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            name: default_name(),
            mascot: default_mascot(),
            global_shortcut: default_shortcut(),
            fallback_shortcut: default_fallback_shortcut(),
            emergency_stop_shortcut: default_stop_shortcut(),
            startup_dialogues: default_startup_dialogues(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeminiConfig {
    #[serde(default = "default_text_model")]
    pub text_model: String,
    #[serde(default = "default_live_model")]
    pub live_model: String,
    #[serde(default = "default_api_key_env")]
    pub api_key_env: String,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            text_model: default_text_model(),
            live_model: default_live_model(),
            api_key_env: default_api_key_env(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanguageConfig {
    #[serde(default = "default_language_mode")]
    pub mode: String,
    #[serde(default = "default_true")]
    pub preserve_technical_terms: bool,
}

impl Default for LanguageConfig {
    fn default() -> Self {
        Self {
            mode: default_language_mode(),
            preserve_technical_terms: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryConfig {
    #[serde(default = "default_hindsight_url")]
    pub hindsight_url: String,
    #[serde(default = "default_memory_categories")]
    pub categories: Vec<String>,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            hindsight_url: default_hindsight_url(),
            categories: default_memory_categories(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObserverConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub approved_folders: Vec<String>,
    #[serde(default)]
    pub allow_continuous_screenshots: bool,
    #[serde(default)]
    pub allow_keystroke_logging: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResearchConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_interval_minutes")]
    pub interval_minutes: u64,
    #[serde(default = "default_research_topics")]
    pub topics: Vec<String>,
}

impl Default for ResearchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_minutes: default_interval_minutes(),
            topics: default_research_topics(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityConfig {
    #[serde(default = "default_true")]
    pub require_approval_for_consequential_actions: bool,
    #[serde(default = "default_true")]
    pub cua_enabled_by_default: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            require_approval_for_consequential_actions: true,
            cua_enabled_by_default: true,
        }
    }
}

fn default_name() -> String {
    "Maya".to_string()
}
fn default_mascot() -> String {
    "mochi".to_string()
}
fn default_shortcut() -> String {
    "Ctrl+Space".to_string()
}
fn default_fallback_shortcut() -> String {
    "Ctrl+Shift+Space".to_string()
}
fn default_stop_shortcut() -> String {
    "Ctrl+Shift+Escape".to_string()
}
fn default_text_model() -> String {
    "gemini-3.5-flash-lite".to_string()
}
fn default_live_model() -> String {
    "gemini-live-1".to_string()
}
fn default_api_key_env() -> String {
    "GEMINI_API_KEY".to_string()
}
fn default_language_mode() -> String {
    "auto".to_string()
}
fn default_hindsight_url() -> String {
    "http://localhost:18888".to_string()
}
fn default_memory_categories() -> Vec<String> {
    vec![
        "profile",
        "projects",
        "knowledge",
        "struggles",
        "research",
        "insights",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}
fn default_interval_minutes() -> u64 {
    180
}
fn default_research_topics() -> Vec<String> {
    vec![
        "AI/ML",
        "LLMs",
        "AI Agents",
        "Deep Learning",
        "Computer Vision",
        "NLP",
        "MLOps",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}
fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe_and_privacy_preserving() {
        let cfg = MayaConfig::default();
        assert_eq!(cfg.app.name, "Maya");
        assert_eq!(cfg.gemini.live_model, "gemini-live-1");
        assert!(!cfg.observer.allow_continuous_screenshots);
        assert!(!cfg.observer.allow_keystroke_logging);
        assert!(cfg.security.cua_enabled_by_default);
        assert!(cfg.security.require_approval_for_consequential_actions);
        assert_eq!(cfg.memory.categories.len(), 6);
    }

    #[test]
    fn parses_partial_toml_with_defaults() {
        let raw = r#"
[app]
mascot = "volt"
global_shortcut = "Ctrl+Shift+Space"

[gemini]
live_model = "gemini-live-1"
"#;
        let cfg = MayaConfig::from_toml_str(raw).unwrap();
        assert_eq!(cfg.app.mascot, "volt");
        assert_eq!(cfg.app.global_shortcut, "Ctrl+Shift+Space");
        assert_eq!(cfg.app.name, "Maya");
        assert_eq!(cfg.memory.hindsight_url, "http://localhost:18888");
        assert!(cfg.security.cua_enabled_by_default);
    }
}

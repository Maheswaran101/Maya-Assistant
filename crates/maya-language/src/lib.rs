use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// Detected or selected response language for Maya.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    English,
    Tamil,
    Tanglish,
}

impl Language {
    pub fn as_str(self) -> &'static str {
        match self {
            Language::English => "english",
            Language::Tamil => "tamil",
            Language::Tanglish => "tanglish",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Language::English => "EN",
            Language::Tamil => "தமிழ்",
            Language::Tanglish => "Tanglish",
        }
    }
}

/// User preference for language handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguageMode {
    #[default]
    Auto,
    English,
    Tamil,
    Tanglish,
}

impl LanguageMode {
    pub fn as_str(self) -> &'static str {
        match self {
            LanguageMode::Auto => "auto",
            LanguageMode::English => "english",
            LanguageMode::Tamil => "tamil",
            LanguageMode::Tanglish => "tanglish",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            LanguageMode::Auto => LanguageMode::English,
            LanguageMode::English => LanguageMode::Tamil,
            LanguageMode::Tamil => LanguageMode::Tanglish,
            LanguageMode::Tanglish => LanguageMode::Auto,
        }
    }
}

impl FromStr for LanguageMode {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(LanguageMode::Auto),
            "english" | "en" => Ok(LanguageMode::English),
            "tamil" | "ta" | "தமிழ்" => Ok(LanguageMode::Tamil),
            "tanglish" => Ok(LanguageMode::Tanglish),
            _ => Err(()),
        }
    }
}

const TANGLISH_MARKERS: &[&str] = &[
    "epdi", "eppadi", "enna", "enaku", "enakku", "iruku", "irukku", "irukkura", "pannu", "panna",
    "pannanum", "panni", "aaguthu", "aagum", "naa", "nee", "indha", "andha", "ithu", "athu",
    "thaa", "sollu", "puriyala", "la", "da", "pa", "venum", "illama", "illai", "romba", "konjam",
    "kudu", "paathuko", "workaaguthu", "theriyala", "seriya", "sari",
];

fn is_tamil_char(ch: char) -> bool {
    ('\u{0B80}'..='\u{0BFF}').contains(&ch)
}

/// Detects whether text is primarily Tamil script, Tanglish (romanized Tamil mixed with English),
/// or English.
pub fn detect_language(text: &str) -> Language {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Language::English;
    }

    if trimmed.chars().any(is_tamil_char) {
        return Language::Tamil;
    }

    let mut marker_hits = 0usize;
    for raw in trimmed.split(|c: char| !c.is_alphanumeric() && c != '-') {
        let lower = raw.to_ascii_lowercase();
        for part in lower.split('-') {
            if TANGLISH_MARKERS.contains(&part) {
                marker_hits += 1;
            }
        }
    }

    if marker_hits >= 1 {
        Language::Tanglish
    } else {
        Language::English
    }
}

/// Resolves the active language from the user's mode preference and message text.
pub fn resolve_language(mode: LanguageMode, message: &str) -> Language {
    match mode {
        LanguageMode::Auto => detect_language(message),
        LanguageMode::English => Language::English,
        LanguageMode::Tamil => Language::Tamil,
        LanguageMode::Tanglish => Language::Tanglish,
    }
}

/// Generates a concise multilingual instruction block for Gemini system prompts.
pub fn system_instruction(target: Language, preserve_technical_terms: bool) -> String {
    let lang_rule = match target {
        Language::English => {
            "Respond in clear, direct English suitable for technical research and engineering."
        }
        Language::Tamil => {
            "Respond naturally in Tamil (தமிழ்) with clear, easy-to-follow explanations."
        }
        Language::Tanglish => {
            "Respond naturally in conversational Tanglish (Tamil written in English letters mixed with English)."
        }
    };

    let tech_rule = if preserve_technical_terms {
        " Always preserve standard AI/ML and programming terms (e.g., transformer, attention, embeddings, inference, backpropagation, Rust, Tauri) in English without awkward literal translation."
    } else {
        ""
    };

    format!("{lang_rule}{tech_rule}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_english_tamil_and_tanglish() {
        assert_eq!(
            detect_language("How does attention work in transformers?"),
            Language::English
        );
        assert_eq!(
            detect_language("Neural network எப்படி வேலை செய்கிறது?"),
            Language::Tamil
        );
        assert_eq!(
            detect_language("Indha transformer architecture-la attention epdi work aaguthu?"),
            Language::Tanglish
        );
    }

    #[test]
    fn respects_explicit_mode_override() {
        assert_eq!(
            resolve_language(LanguageMode::Tamil, "Hello Maya"),
            Language::Tamil
        );
        assert_eq!(
            resolve_language(LanguageMode::Auto, "Hello Maya"),
            Language::English
        );
    }

    #[test]
    fn cycles_language_modes() {
        assert_eq!(LanguageMode::Auto.cycle(), LanguageMode::English);
        assert_eq!(LanguageMode::English.cycle(), LanguageMode::Tamil);
        assert_eq!(LanguageMode::Tamil.cycle(), LanguageMode::Tanglish);
        assert_eq!(LanguageMode::Tanglish.cycle(), LanguageMode::Auto);
    }

    #[test]
    fn system_prompt_preserves_technical_terms() {
        let prompt = system_instruction(Language::Tanglish, true);
        assert!(prompt.contains("Tanglish"));
        assert!(prompt.contains("transformer"));
    }
}

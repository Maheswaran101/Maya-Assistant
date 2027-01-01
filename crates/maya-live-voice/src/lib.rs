use maya_language::{system_instruction, Language};
use maya_security::EmergencyStop;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Default Gemini Live API WebSocket endpoint (v1beta BidiGenerateContent).
pub const GEMINI_LIVE_WS_BASE: &str =
    "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

/// Configuration for a real-time Gemini Live voice session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSessionConfig {
    pub model: String,
    pub voice_name: String,
    pub target_language: Language,
    pub preserve_technical_terms: bool,
    pub enable_proactive_audio: bool,
}

impl Default for LiveSessionConfig {
    fn default() -> Self {
        Self {
            model: "gemini-live-1".to_string(),
            voice_name: "Fola".to_string(),
            target_language: Language::English,
            preserve_technical_terms: true,
            enable_proactive_audio: true,
        }
    }
}

/// High-level state of Maya's bidirectional voice session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveVoiceState {
    Disconnected,
    Connecting,
    Listening,
    Speaking,
    Interrupted,
    Stopped,
}

/// Normalized server event parsed from Gemini Live WebSocket frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveServerEvent {
    SetupComplete,
    AudioBase64 { mime_type: String, data: String },
    TextDelta { text: String },
    Interrupted,
    TurnComplete,
    Unknown,
}

/// State machine coordinating barge-in (interruptions) and emergency stop.
#[derive(Debug, Clone)]
pub struct LiveSessionController {
    state: LiveVoiceState,
    config: LiveSessionConfig,
    emergency_stop: EmergencyStop,
}

impl LiveSessionController {
    pub fn new(config: LiveSessionConfig, emergency_stop: EmergencyStop) -> Self {
        Self {
            state: LiveVoiceState::Disconnected,
            config,
            emergency_stop,
        }
    }

    pub fn state(&self) -> LiveVoiceState {
        if self.emergency_stop.is_triggered() {
            LiveVoiceState::Stopped
        } else {
            self.state
        }
    }

    pub fn config(&self) -> &LiveSessionConfig {
        &self.config
    }

    pub fn mark_listening(&mut self) {
        if self.emergency_stop.is_triggered() {
            self.state = LiveVoiceState::Stopped;
            return;
        }
        self.state = LiveVoiceState::Listening;
    }

    pub fn mark_speaking(&mut self) {
        if self.emergency_stop.is_triggered() {
            self.state = LiveVoiceState::Stopped;
            return;
        }
        self.state = LiveVoiceState::Speaking;
    }

    /// Handles local VAD speech-start during Maya playback (immediate barge-in).
    pub fn on_user_speech_started(&mut self) -> bool {
        if self.emergency_stop.is_triggered() {
            self.state = LiveVoiceState::Stopped;
            return false;
        }
        if self.state == LiveVoiceState::Speaking {
            self.state = LiveVoiceState::Interrupted;
            return true;
        }
        self.state = LiveVoiceState::Listening;
        false
    }

    pub fn build_setup_payload(&self) -> Value {
        let model_path = if self.config.model.starts_with("models/") {
            self.config.model.clone()
        } else {
            format!("models/{}", self.config.model)
        };

        let sys_text = format!(
            "You are Maya, Mahes's real-time personal AI research and work companion. Speak concisely and naturally. {}",
            system_instruction(self.config.target_language, self.config.preserve_technical_terms)
        );

        json!({
            "setup": {
                "model": model_path,
                "generationConfig": {
                    "responseModalities": ["AUDIO"],
                    "speechConfig": {
                        "voiceConfig": {
                            "prebuiltVoiceConfig": {
                                "voiceName": self.config.voice_name
                            }
                        }
                    }
                },
                "systemInstruction": {
                    "parts": [{ "text": sys_text }]
                }
            }
        })
    }

    pub fn build_audio_input_payload(pcm16_base64: &str) -> Value {
        json!({
            "realtimeInput": {
                "mediaChunks": [{
                    "mimeType": "audio/pcm;rate=16000",
                    "data": pcm16_base64
                }]
            }
        })
    }

    pub fn parse_server_message(raw: &Value) -> LiveServerEvent {
        if raw.get("setupComplete").is_some() {
            return LiveServerEvent::SetupComplete;
        }

        if let Some(content) = raw.get("serverContent") {
            if content
                .get("interrupted")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return LiveServerEvent::Interrupted;
            }
            if let Some(parts) = content
                .get("modelTurn")
                .and_then(|t| t.get("parts"))
                .and_then(|p| p.as_array())
            {
                for part in parts {
                    if let Some(inline) = part.get("inlineData") {
                        if let Some(data) = inline.get("data").and_then(|d| d.as_str()) {
                            let mime_type = inline
                                .get("mimeType")
                                .and_then(|m| m.as_str())
                                .unwrap_or("audio/pcm;rate=24000")
                                .to_string();
                            return LiveServerEvent::AudioBase64 {
                                mime_type,
                                data: data.to_string(),
                            };
                        }
                    }
                    if let Some(text) = part.get("text").and_then(|t| t.as_str()) {
                        return LiveServerEvent::TextDelta {
                            text: text.to_string(),
                        };
                    }
                }
            }
            if content
                .get("turnComplete")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return LiveServerEvent::TurnComplete;
            }
        }

        LiveServerEvent::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_payload_uses_configured_model_and_tanglish_prompt() {
        let ctrl = LiveSessionController::new(
            LiveSessionConfig {
                model: "gemini-live-1".to_string(),
                target_language: Language::Tanglish,
                ..Default::default()
            },
            EmergencyStop::new(),
        );
        let payload = ctrl.build_setup_payload();
        assert_eq!(payload["setup"]["model"], "models/gemini-live-1");
        let prompt = payload["setup"]["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .unwrap();
        assert!(prompt.contains("Tanglish"));
        assert!(prompt.contains("Mahes"));
    }

    #[test]
    fn barge_in_interrupts_when_speaking_and_respects_emergency_stop() {
        let stop = EmergencyStop::new();
        let mut ctrl = LiveSessionController::new(LiveSessionConfig::default(), stop.clone());

        ctrl.mark_speaking();
        assert_eq!(ctrl.state(), LiveVoiceState::Speaking);
        assert!(ctrl.on_user_speech_started());
        assert_eq!(ctrl.state(), LiveVoiceState::Interrupted);

        stop.trigger();
        assert_eq!(ctrl.state(), LiveVoiceState::Stopped);
        assert!(!ctrl.on_user_speech_started());
    }

    #[test]
    fn parses_live_server_events() {
        assert_eq!(
            LiveSessionController::parse_server_message(&json!({ "setupComplete": {} })),
            LiveServerEvent::SetupComplete
        );
        assert_eq!(
            LiveSessionController::parse_server_message(
                &json!({ "serverContent": { "interrupted": true } })
            ),
            LiveServerEvent::Interrupted
        );
        assert_eq!(
            LiveSessionController::parse_server_message(
                &json!({ "serverContent": { "turnComplete": true } })
            ),
            LiveServerEvent::TurnComplete
        );
    }
}

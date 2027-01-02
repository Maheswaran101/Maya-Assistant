use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use maya_language::{system_instruction, Language};
use maya_security::EmergencyStop;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

/// Default Gemini Live API WebSocket endpoint (v1beta BidiGenerateContent).
pub const GEMINI_LIVE_WS_BASE: &str =
    "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

#[derive(Debug, Error)]
pub enum LiveVoiceError {
    #[error("WebSocket error: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("timed out waiting for Gemini Live setupComplete")]
    SetupTimeout,
    #[error("Gemini Live session closed before setup completed (code: {code:?}, reason: {reason})")]
    ClosedEarly { code: Option<u16>, reason: String },
    #[error("Gemini Live setup error: {0}")]
    SetupError(String),
    #[error("Emergency stop is active")]
    EmergencyStopped,
}

/// Configuration for a real-time Gemini Live voice session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSessionConfig {
    pub model: String,
    pub voice_name: String,
    pub target_language: Language,
    pub preserve_technical_terms: bool,
    pub memory_context: Option<String>,
}

impl Default for LiveSessionConfig {
    fn default() -> Self {
        Self {
            model: "gemini-live-1".to_string(),
            voice_name: "Fola".to_string(),
            target_language: Language::English,
            preserve_technical_terms: true,
            memory_context: None,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveServerEvent {
    SetupComplete,
    AudioBase64 { mime_type: String, data: String },
    InputTranscript { text: String },
    OutputTranscript { text: String },
    TextDelta { text: String },
    ToolCall { name: String, id: String, args: Value },
    Interrupted,
    TurnComplete,
    GoAway { time_left: Option<String> },
    Unknown,
}

fn truncate_snippet(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let snippet: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{snippet}...")
    } else {
        snippet
    }
}

/// Filters tiny leading all-zero PCM chunks (`<= 4` decoded bytes) per Gemini Live guidance.
pub fn is_tiny_zero_pcm_chunk(base64_data: &str) -> bool {
    match BASE64.decode(base64_data.trim()) {
        Ok(bytes) => bytes.is_empty() || (bytes.len() <= 4 && bytes.iter().all(|&b| b == 0)),
        Err(_) => true,
    }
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

        let memory_block = self
            .config
            .memory_context
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!("\n{s}"))
            .unwrap_or_default();

        let sys_text = format!(
            "Maya: precise voice assistant for Mahes (Win11). Match EN/Tamil/Tanglish. STRICT OBEDIENCE: Do ONLY what Mahes explicitly asks — never perform extra clicks, typing, app launches, or unrequested actions. If a target field/app is ambiguous, ask one short clarifying question instead of guessing. ACCURACY: Before clicking or typing on an unfamiliar screen, call inspect_ui_tree (prefer click_element over raw click coords), confirm focus, and execute cleanly. WORK ANALYSIS & DEEP RESEARCH: For 'what am I working on' / 'I am stuck here' / 'how do I do this' questions, ALWAYS call get_desktop_context FIRST to read the active window title, recent tabs, and live visible UI text; then call deep_research (and googleSearch when helpful) to give accurate, step-by-step guidance. Tools: get_desktop_context, deep_research, open_app, focus_window, inspect_ui_tree, click_element, click, type_text, press_key, get_screen_info, run_shell. When a multi-step task finishes, say: \"I've finished everything. Please check it.\" Reply briefly. {}{memory_block}",
            system_instruction(self.config.target_language, self.config.preserve_technical_terms)
        );

        json!({
            "setup": {
                "model": model_path,
                "generationConfig": {
                    "responseModalities": ["AUDIO"],
                    "thinkingConfig": {
                        "thinkingLevel": "MINIMAL"
                    },
                    "speechConfig": {
                        "voiceConfig": {
                            "prebuiltVoiceConfig": {
                                "voiceName": self.config.voice_name
                            }
                        }
                    }
                },
                "contextWindowCompression": {
                    "slidingWindow": {}
                },
                "inputAudioTranscription": {},
                "outputAudioTranscription": {},
                "tools": [
                    { "googleSearch": {} },
                    {
                        "functionDeclarations": [
                            {
                                "name": "open_app",
                                "description": "Open Windows app or URL",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {
                                        "name": { "type": "STRING" }
                                    },
                                    "required": ["name"]
                                }
                            },
                            {
                                "name": "focus_window",
                                "description": "Focus open window",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {
                                        "title_contains": { "type": "STRING" }
                                    },
                                    "required": ["title_contains"]
                                }
                            },
                            {
                                "name": "get_desktop_context",
                                "description": "Active window title, recent windows, and live visible UI text snapshot of current work",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {}
                                }
                            },
                            {
                                "name": "deep_research",
                                "description": "Run deep research (arXiv + GitHub + web grounding) on Mahes's current problem or topic",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {
                                        "topic": { "type": "STRING" }
                                    },
                                    "required": ["topic"]
                                }
                            },
                            {
                                "name": "get_screen_info",
                                "description": "Screen size & cursor x,y",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {}
                                }
                            },
                            {
                                "name": "inspect_ui_tree",
                                "description": "Active window UI controls with @(x,y) centers",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {}
                                }
                            },
                            {
                                "name": "click_element",
                                "description": "Invoke or click named UI control directly",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {
                                        "name": { "type": "STRING" }
                                    },
                                    "required": ["name"]
                                }
                            },
                            {
                                "name": "click",
                                "description": "Move cursor and click x,y",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {
                                        "x": { "type": "INTEGER" },
                                        "y": { "type": "INTEGER" }
                                    },
                                    "required": ["x", "y"]
                                }
                            },
                            {
                                "name": "type_text",
                                "description": "Type plain text into focused field",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {
                                        "text": { "type": "STRING" }
                                    },
                                    "required": ["text"]
                                }
                            },
                            {
                                "name": "press_key",
                                "description": "SendKeys combo e.g. {ENTER}, ^c, ^v, %{TAB}",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {
                                        "key": { "type": "STRING" }
                                    },
                                    "required": ["key"]
                                }
                            },
                            {
                                "name": "run_shell",
                                "description": "Safe Windows command",
                                "parameters": {
                                    "type": "OBJECT",
                                    "properties": {
                                        "command": { "type": "STRING" }
                                    },
                                    "required": ["command"]
                                }
                            }
                        ]
                    }
                ],
                "systemInstruction": {
                    "parts": [{ "text": sys_text }]
                }
            }
        })
    }

    /// Builds a `toolResponse` frame returning a function call execution result to Gemini Live.
    /// Wraps non-object JSON values in `{"result": value}` so Gemini Live never rejects them.
    pub fn build_tool_response_payload(id: &str, name: &str, result: Value) -> Value {
        let response = if result.is_object() {
            result
        } else {
            json!({ "result": result })
        };
        json!({
            "toolResponse": {
                "functionResponses": [{
                    "id": id,
                    "name": name,
                    "response": response
                }]
            }
        })
    }

    /// Builds a `realtimeInput.audio` frame carrying 16 kHz mono PCM16 base64 data.
    pub fn build_audio_input_payload(pcm16_base64: &str) -> Value {
        json!({
            "realtimeInput": {
                "audio": {
                    "mimeType": "audio/pcm;rate=16000",
                    "data": pcm16_base64
                }
            }
        })
    }

    /// Signals end-of-speech / mic pause to flush server-side audio buffers.
    pub fn build_audio_stream_end_payload() -> Value {
        json!({
            "realtimeInput": {
                "audioStreamEnd": true
            }
        })
    }

    /// Sends a discrete text prompt into an active Live session.
    pub fn build_text_input_payload(text: &str) -> Value {
        json!({
            "realtimeInput": {
                "text": text
            }
        })
    }

    /// Parses one server WebSocket frame into one or more normalized events.
    pub fn parse_server_messages(raw: &Value) -> Vec<LiveServerEvent> {
        let mut events = Vec::new();

        if raw.get("setupComplete").is_some() {
            events.push(LiveServerEvent::SetupComplete);
            return events;
        }

        if let Some(go_away) = raw.get("goAway") {
            let time_left = go_away
                .get("timeLeft")
                .and_then(|v| v.as_str())
                .map(String::from);
            events.push(LiveServerEvent::GoAway { time_left });
        }

        if let Some(tool_call) = raw.get("toolCall") {
            if let Some(calls) = tool_call.get("functionCalls").and_then(|v| v.as_array()) {
                for call in calls {
                    let name = call
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let id = call
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let args = call.get("args").cloned().unwrap_or(Value::Null);
                    if name.is_empty() {
                        eprintln!(
                            "[maya-live-voice] warning: ignoring ToolCall with empty name (id={id:?})"
                        );
                    } else {
                        events.push(LiveServerEvent::ToolCall { name, id, args });
                    }
                }
            }
        }

        if let Some(content) = raw.get("serverContent") {
            if content
                .get("interrupted")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                events.push(LiveServerEvent::Interrupted);
            }

            if let Some(input_tr) = content.get("inputTranscription") {
                if let Some(text) = input_tr.get("text").and_then(|v| v.as_str()) {
                    if !text.is_empty() {
                        events.push(LiveServerEvent::InputTranscript {
                            text: text.to_string(),
                        });
                    }
                }
            }

            if let Some(output_tr) = content.get("outputTranscription") {
                if let Some(text) = output_tr.get("text").and_then(|v| v.as_str()) {
                    if !text.is_empty() {
                        events.push(LiveServerEvent::OutputTranscript {
                            text: text.to_string(),
                        });
                    }
                }
            }

            if let Some(parts) = content
                .get("modelTurn")
                .and_then(|t| t.get("parts"))
                .and_then(|p| p.as_array())
            {
                for part in parts {
                    if let Some(inline) = part.get("inlineData") {
                        if let Some(data) = inline.get("data").and_then(|d| d.as_str()) {
                            if !is_tiny_zero_pcm_chunk(data) {
                                let mime_type = inline
                                    .get("mimeType")
                                    .and_then(|m| m.as_str())
                                    .unwrap_or("audio/pcm;rate=24000")
                                    .to_string();
                                events.push(LiveServerEvent::AudioBase64 {
                                    mime_type,
                                    data: data.to_string(),
                                });
                            }
                        }
                    }
                    if let Some(text) = part.get("text").and_then(|t| t.as_str()) {
                        if !text.is_empty() {
                            events.push(LiveServerEvent::TextDelta {
                                text: text.to_string(),
                            });
                        }
                    }
                }
            }

            if content
                .get("turnComplete")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                events.push(LiveServerEvent::TurnComplete);
            }
        }

        if events.is_empty() {
            eprintln!(
                "[maya-live-voice] warning: unrecognized server event: {}",
                truncate_snippet(&raw.to_string(), 200)
            );
            events.push(LiveServerEvent::Unknown);
        }
        events
    }

    pub fn parse_server_message(raw: &Value) -> LiveServerEvent {
        Self::parse_server_messages(raw)
            .into_iter()
            .next()
            .unwrap_or(LiveServerEvent::Unknown)
    }
}

pub type WsSink = SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, Message>;
pub type WsStream = SplitStream<WebSocketStream<MaybeTlsStream<TcpStream>>>;

/// Opens a live `BidiGenerateContent` WebSocket session, sends setup, and waits for `setupComplete`.
pub async fn connect_live_session(
    api_key: &str,
    config: LiveSessionConfig,
    emergency_stop: EmergencyStop,
) -> Result<(WsSink, WsStream), LiveVoiceError> {
    if emergency_stop.is_triggered() {
        return Err(LiveVoiceError::EmergencyStopped);
    }

    let url = format!("{GEMINI_LIVE_WS_BASE}?key={api_key}");
    let (ws_stream, _) = connect_async(&url).await?;
    let (mut sink, mut stream) = ws_stream.split();

    let ctrl = LiveSessionController::new(config, emergency_stop);
    let setup_json = serde_json::to_string(&ctrl.build_setup_payload())?;
    sink.send(Message::Text(setup_json.into())).await?;

    let setup_wait = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(msg) = stream.next().await {
            let msg = msg?;
            let text = match msg {
                Message::Text(t) => t.to_string(),
                Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                Message::Close(frame) => {
                    let (code, reason) = match frame {
                        Some(f) => (Some(u16::from(f.code)), f.reason.to_string()),
                        None => (None, "no close frame".to_string()),
                    };
                    return Err(LiveVoiceError::ClosedEarly { code, reason });
                }
                _ => continue,
            };
            if let Ok(val) = serde_json::from_str::<Value>(&text) {
                if val.get("setupComplete").is_some() {
                    return Ok(());
                }
                if let Some(err) = val.get("error") {
                    let msg = err
                        .get("message")
                        .and_then(|m| m.as_str())
                        .map(String::from)
                        .unwrap_or_else(|| err.to_string());
                    return Err(LiveVoiceError::SetupError(msg));
                }
                eprintln!(
                    "[maya-live-voice] warning: unexpected frame during handshake: {}",
                    truncate_snippet(&text, 200)
                );
            } else {
                eprintln!(
                    "[maya-live-voice] warning: non-JSON frame during handshake: {}",
                    truncate_snippet(&text, 200)
                );
            }
        }
        Err(LiveVoiceError::ClosedEarly {
            code: None,
            reason: "stream ended unexpectedly".to_string(),
        })
    })
    .await;

    match setup_wait {
        Ok(Ok(())) => Ok((sink, stream)),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(LiveVoiceError::SetupTimeout),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_payload_uses_configured_model_transcription_and_tanglish() {
        let ctrl = LiveSessionController::new(
            LiveSessionConfig {
                model: "gemini-live-1".to_string(),
                target_language: Language::Tanglish,
                memory_context: Some("Mahes likes Rust and Tauri.".to_string()),
                ..Default::default()
            },
            EmergencyStop::new(),
        );
        let payload = ctrl.build_setup_payload();
        assert_eq!(payload["setup"]["model"], "models/gemini-live-1");
        assert!(payload["setup"].get("inputAudioTranscription").is_some());
        assert!(payload["setup"].get("outputAudioTranscription").is_some());
        let prompt = payload["setup"]["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .unwrap();
        assert!(prompt.contains("Tanglish"));
        assert!(prompt.contains("Mahes likes Rust and Tauri."));
    }

    #[test]
    fn audio_input_payload_uses_realtime_audio_field() {
        let payload = LiveSessionController::build_audio_input_payload("AAAA");
        assert_eq!(
            payload["realtimeInput"]["audio"]["mimeType"],
            "audio/pcm;rate=16000"
        );
        assert_eq!(payload["realtimeInput"]["audio"]["data"], "AAAA");
    }

    #[test]
    fn filters_tiny_zero_pcm_chunks() {
        assert!(is_tiny_zero_pcm_chunk(&BASE64.encode([0u8, 0u8])));
        assert!(is_tiny_zero_pcm_chunk(&BASE64.encode([0u8, 0u8, 0u8, 0u8])));
        assert!(!is_tiny_zero_pcm_chunk(&BASE64.encode([10u8, 20u8, 30u8, 40u8, 50u8, 60u8])));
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
    fn parses_live_server_events_including_transcripts_and_go_away() {
        let events = LiveSessionController::parse_server_messages(&json!({
            "serverContent": {
                "inputTranscription": { "text": "Vanakkam Maya" },
                "outputTranscription": { "text": "Vanakkam Mahes!" },
                "turnComplete": true
            }
        }));
        assert_eq!(events.len(), 3);
        assert!(events.contains(&LiveServerEvent::InputTranscript {
            text: "Vanakkam Maya".to_string()
        }));
        assert!(events.contains(&LiveServerEvent::OutputTranscript {
            text: "Vanakkam Mahes!".to_string()
        }));
        assert!(events.contains(&LiveServerEvent::TurnComplete));

        assert_eq!(
            LiveSessionController::parse_server_message(
                &json!({ "goAway": { "timeLeft": "45s" } })
            ),
            LiveServerEvent::GoAway {
                time_left: Some("45s".to_string())
            }
        );
    }

    #[test]
    fn tool_response_wraps_non_object_values() {
        let wrapped = LiveSessionController::build_tool_response_payload(
            "call-1",
            "open_app",
            json!("opened"),
        );
        assert_eq!(
            wrapped["toolResponse"]["functionResponses"][0]["response"],
            json!({ "result": "opened" })
        );

        let obj = LiveSessionController::build_tool_response_payload(
            "call-2",
            "get_screen_info",
            json!({ "width": 1920, "height": 1080 }),
        );
        assert_eq!(
            obj["toolResponse"]["functionResponses"][0]["response"],
            json!({ "width": 1920, "height": 1080 })
        );
    }

    #[test]
    fn empty_name_tool_call_is_ignored_and_errors_preserve_detail() {
        let events = LiveSessionController::parse_server_messages(&json!({
            "toolCall": {
                "functionCalls": [{ "id": "empty-1", "name": "", "args": {} }]
            }
        }));
        assert_eq!(events, vec![LiveServerEvent::Unknown]);

        let err = LiveVoiceError::ClosedEarly {
            code: Some(1008),
            reason: "policy violation".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("1008"));
        assert!(msg.contains("policy violation"));

        let setup_err = LiveVoiceError::SetupError("bad model".to_string());
        assert!(setup_err.to_string().contains("bad model"));
    }
}

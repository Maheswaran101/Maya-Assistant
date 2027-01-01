use maya_core::{MayaConfig, MayaState, RuntimeSnapshot};
use maya_gemini::{ChatMessage, FunctionCall, GeminiClient, GeminiStatus, GenerateOptions, GroundingSource};
use maya_language::{resolve_language, system_instruction, LanguageMode};
use maya_security::SecurityPolicy;
use serde::Serialize;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;
use tauri::State;

pub struct AppState {
    pub runtime: Mutex<RuntimeSnapshot>,
    pub history: Mutex<Vec<ChatMessage>>,
    pub security: SecurityPolicy,
    pub gemini: GeminiClient,
    pub live_model: String,
    pub preserve_technical_terms: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MayaChatReply {
    pub text: String,
    pub detected_language: String,
    pub grounding_sources: Vec<GroundingSource>,
    pub function_calls: Vec<FunctionCall>,
}

fn load_env_files() {
    for candidate in [".env", "../.env", "../../.env"] {
        let path = PathBuf::from(candidate);
        if path.exists() {
            let _ = dotenvy::from_path(path);
            return;
        }
    }
}

fn load_maya_config() -> MayaConfig {
    for candidate in ["config/maya.toml", "../config/maya.toml", "../../config/maya.toml"] {
        let path = PathBuf::from(candidate);
        if path.exists() {
            return MayaConfig::load_or_default(path);
        }
    }
    MayaConfig::default()
}

#[tauri::command]
fn get_runtime_snapshot(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    state
        .runtime
        .lock()
        .map(|s| s.clone())
        .map_err(|_| "failed to lock Maya runtime state".to_string())
}

#[tauri::command]
fn get_gemini_status(state: State<'_, AppState>) -> GeminiStatus {
    state.gemini.status(state.live_model.clone())
}

#[tauri::command]
fn set_maya_state(state: State<'_, AppState>, next: String) -> Result<RuntimeSnapshot, String> {
    let parsed = MayaState::from_str(&next).map_err(|e| e.to_string())?;
    let mut guard = state
        .runtime
        .lock()
        .map_err(|_| "failed to lock Maya runtime state".to_string())?;
    guard.set_state(parsed);
    Ok(guard.clone())
}

#[tauri::command]
fn activate_maya_background(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    state.security.emergency_stop().reset();
    let mut guard = state
        .runtime
        .lock()
        .map_err(|_| "failed to lock Maya runtime state".to_string())?;
    guard.activate_background();
    Ok(guard.clone())
}

#[tauri::command]
fn pause_maya(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    let mut guard = state
        .runtime
        .lock()
        .map_err(|_| "failed to lock Maya runtime state".to_string())?;
    guard.pause();
    Ok(guard.clone())
}

#[tauri::command]
fn resume_maya(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    state.security.emergency_stop().reset();
    let mut guard = state
        .runtime
        .lock()
        .map_err(|_| "failed to lock Maya runtime state".to_string())?;
    guard.resume();
    Ok(guard.clone())
}

#[tauri::command]
fn set_language_mode(state: State<'_, AppState>, mode: String) -> Result<RuntimeSnapshot, String> {
    let parsed = LanguageMode::from_str(&mode)
        .map_err(|_| format!("invalid language mode: '{mode}'"))?;
    let mut guard = state
        .runtime
        .lock()
        .map_err(|_| "failed to lock Maya runtime state".to_string())?;
    guard.active_language_mode = parsed.as_str().to_string();
    Ok(guard.clone())
}

#[tauri::command]
fn trigger_emergency_stop(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    state.security.emergency_stop().trigger();
    let mut guard = state
        .runtime
        .lock()
        .map_err(|_| "failed to lock Maya runtime state".to_string())?;
    guard.pause();
    Ok(guard.clone())
}

#[tauri::command]
fn clear_chat_history(state: State<'_, AppState>) -> Result<(), String> {
    let mut history = state
        .history
        .lock()
        .map_err(|_| "failed to lock chat history".to_string())?;
    history.clear();
    Ok(())
}

#[tauri::command]
async fn chat_with_maya(
    state: State<'_, AppState>,
    message: String,
    use_search: Option<bool>,
) -> Result<MayaChatReply, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Message cannot be empty".to_string());
    }

    let mode = {
        let mut rt = state
            .runtime
            .lock()
            .map_err(|_| "failed to lock Maya runtime state".to_string())?;
        rt.set_state(MayaState::Thinking);
        LanguageMode::from_str(&rt.active_language_mode).unwrap_or(LanguageMode::Auto)
    };

    let target_language = resolve_language(mode, trimmed);
    let sys_prompt = format!(
        "You are Maya, a personal AI research and work companion. Be clear, concise, and helpful. {}",
        system_instruction(target_language, state.preserve_technical_terms)
    );

    let messages = {
        let mut hist = state
            .history
            .lock()
            .map_err(|_| "failed to lock chat history".to_string())?;
        hist.push(ChatMessage::user(trimmed));
        // Keep the last 20 turns so requests stay fast and low-cost.
        if hist.len() > 20 {
            let drain_count = hist.len() - 20;
            hist.drain(0..drain_count);
        }
        hist.clone()
    };

    let options = GenerateOptions {
        system_instruction: Some(sys_prompt),
        use_search_grounding: use_search.unwrap_or(false),
        function_declarations: Vec::new(),
        temperature: Some(0.5),
    };

    match state.gemini.generate(&messages, &options).await {
        Ok(resp) => {
            if let Ok(mut hist) = state.history.lock() {
                hist.push(ChatMessage::model(resp.text.clone()));
            }
            if let Ok(mut rt) = state.runtime.lock() {
                rt.set_state(MayaState::Speaking);
            }
            Ok(MayaChatReply {
                text: resp.text,
                detected_language: target_language.display_label().to_string(),
                grounding_sources: resp.grounding_sources,
                function_calls: resp.function_calls,
            })
        }
        Err(err) => {
            if let Ok(mut rt) = state.runtime.lock() {
                rt.set_state(MayaState::Error);
            }
            Err(err.to_string())
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    load_env_files();
    let config = load_maya_config();
    let approved_folders: Vec<PathBuf> = config
        .observer
        .approved_folders
        .iter()
        .map(PathBuf::from)
        .collect();
    let security = SecurityPolicy::new(
        config.security.require_approval_for_consequential_actions,
        config.security.cua_enabled_by_default,
        approved_folders,
    );
    let runtime = RuntimeSnapshot::from_config(&config);
    let gemini = GeminiClient::from_env(config.gemini.text_model, config.gemini.api_key_env);

    tauri::Builder::default()
        .manage(AppState {
            runtime: Mutex::new(runtime),
            history: Mutex::new(Vec::new()),
            security,
            gemini,
            live_model: config.gemini.live_model,
            preserve_technical_terms: config.language.preserve_technical_terms,
        })
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            get_runtime_snapshot,
            get_gemini_status,
            set_maya_state,
            activate_maya_background,
            pause_maya,
            resume_maya,
            set_language_mode,
            trigger_emergency_stop,
            clear_chat_history,
            chat_with_maya,
        ])
        .run(tauri::generate_context!())
        .expect("Maya failed to start");
}

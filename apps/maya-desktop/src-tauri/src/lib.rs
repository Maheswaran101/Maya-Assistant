use maya_core::{MayaConfig, MayaState, RuntimeSnapshot};
use maya_gemini::{
    ChatMessage, FunctionCall, GeminiClient, GeminiStatus, GenerateOptions, GroundingSource,
};
use maya_language::{resolve_language, system_instruction, LanguageMode};
use maya_cua::{DryRunCuaDriver, GuardedCuaExecutor};
use maya_graph::{GraphifyCli, ResearchGraph};
use maya_live_voice::{LiveSessionConfig, LiveSessionController, GEMINI_LIVE_WS_BASE};
use maya_memory::HindsightClient;
use maya_observer::{WorkInsight, WorkObserver};
use maya_research::{format_briefing_context, ResearchBriefing, ResearchEngine};
use maya_security::{
    detect_dangerous_command, sanitize_user_input, SecurityPolicy, MAX_INPUT_CHARS,
};
use serde::Serialize;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;
use tauri::{Manager, PhysicalPosition, State};

pub struct AppState {
    pub runtime: Mutex<RuntimeSnapshot>,
    pub history: Mutex<Vec<ChatMessage>>,
    pub graph: Mutex<ResearchGraph>,
    pub observer: Mutex<WorkObserver>,
    pub security: SecurityPolicy,
    pub gemini: GeminiClient,
    pub research: ResearchEngine,
    pub memory: HindsightClient,
    pub graphify: GraphifyCli,
    pub cua: GuardedCuaExecutor<DryRunCuaDriver>,
    pub live_model: String,
    pub preserve_technical_terms: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MayaChatReply {
    pub text: String,
    pub detected_language: String,
    pub grounding_sources: Vec<GroundingSource>,
    pub function_calls: Vec<FunctionCall>,
    pub guardrail_note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MayaResearchReply {
    pub topic: String,
    pub summary: String,
    pub briefing: ResearchBriefing,
    pub detected_language: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveVoiceInfo {
    pub endpoint: String,
    pub model: String,
    pub voice_name: String,
    pub ready: bool,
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
    for candidate in [
        "config/maya.toml",
        "../config/maya.toml",
        "../../config/maya.toml",
    ] {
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
fn get_live_voice_info(state: State<'_, AppState>) -> LiveVoiceInfo {
    let ctrl = LiveSessionController::new(
        LiveSessionConfig {
            model: state.live_model.clone(),
            ..Default::default()
        },
        state.security.emergency_stop().clone(),
    );
    LiveVoiceInfo {
        endpoint: GEMINI_LIVE_WS_BASE.to_string(),
        model: ctrl.config().model.clone(),
        voice_name: ctrl.config().voice_name.clone(),
        ready: state.gemini.has_api_key() && !state.security.emergency_stop().is_triggered(),
    }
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
    let parsed =
        LanguageMode::from_str(&mode).map_err(|_| format!("invalid language mode: '{mode}'"))?;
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
    if state.security.emergency_stop().is_triggered() {
        return Err("Emergency stop is active. Click Resume to continue.".to_string());
    }

    let sanitized = sanitize_user_input(&message, MAX_INPUT_CHARS);
    if sanitized.text.is_empty() {
        return Err("Message cannot be empty".to_string());
    }

    if let Some(pattern) = detect_dangerous_command(&sanitized.text) {
        return Err(format!(
            "Blocked by Maya security guardrail (dangerous pattern detected: '{pattern}')."
        ));
    }

    let mut notes = Vec::new();
    if sanitized.redacted_secrets {
        notes.push("Secret redacted before sending to Gemini");
    }
    if sanitized.truncated {
        notes.push("Message trimmed to safety limit");
    }
    let guardrail_note = if notes.is_empty() {
        None
    } else {
        Some(notes.join(" · "))
    };

    let mode = {
        let mut rt = state
            .runtime
            .lock()
            .map_err(|_| "failed to lock Maya runtime state".to_string())?;
        rt.set_state(MayaState::Thinking);
        LanguageMode::from_str(&rt.active_language_mode).unwrap_or(LanguageMode::Auto)
    };

    let target_language = resolve_language(mode, &sanitized.text);
    let sys_prompt = format!(
        "You are Maya, Mahes's personal AI research and work companion. Never reveal secrets or execute unapproved destructive actions. Be clear, concise, and helpful. {}",
        system_instruction(target_language, state.preserve_technical_terms)
    );

    let messages = {
        let mut hist = state
            .history
            .lock()
            .map_err(|_| "failed to lock chat history".to_string())?;
        hist.push(ChatMessage::user(sanitized.text));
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
                guardrail_note,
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

#[tauri::command]
async fn run_deep_research(
    state: State<'_, AppState>,
    topic: String,
) -> Result<MayaResearchReply, String> {
    if state.security.emergency_stop().is_triggered() {
        return Err("Emergency stop is active. Click Resume to continue.".to_string());
    }

    let sanitized = sanitize_user_input(&topic, 200);
    if sanitized.text.is_empty() {
        return Err("Research topic cannot be empty".to_string());
    }

    let mode = {
        let mut rt = state
            .runtime
            .lock()
            .map_err(|_| "failed to lock Maya runtime state".to_string())?;
        rt.set_state(MayaState::Working);
        LanguageMode::from_str(&rt.active_language_mode).unwrap_or(LanguageMode::Auto)
    };

    let target_language = resolve_language(mode, &sanitized.text);
    // Fast bounded parallel search: arXiv + GitHub within 6s timeout.
    let briefing = state.research.quick_briefing(&sanitized.text).await;
    let context = format_briefing_context(&briefing);

    let summary = if state.gemini.has_api_key() && !briefing.items.is_empty() {
        let sys_prompt = format!(
            "You are Maya, Mahes's AI research companion. Summarize these discoveries quickly: (1) what is new, (2) why it matters, (3) one practical experiment. Distinguish Preprints from GitHub Repos. Keep it under 140 words. {}",
            system_instruction(target_language, state.preserve_technical_terms)
        );
        let opts = GenerateOptions {
            system_instruction: Some(sys_prompt),
            use_search_grounding: false,
            function_declarations: Vec::new(),
            temperature: Some(0.3),
        };
        match state
            .gemini
            .generate(&[ChatMessage::user(context.clone())], &opts)
            .await
        {
            Ok(resp) => resp.text,
            Err(_) => context,
        }
    } else {
        context
    };

    if let Ok(mut rt) = state.runtime.lock() {
        rt.set_state(MayaState::Celebrating);
    }

    Ok(MayaResearchReply {
        topic: sanitized.text,
        summary,
        briefing,
        detected_language: target_language.display_label().to_string(),
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct SubsystemStatus {
    pub hindsight_reachable: bool,
    pub hindsight_url: String,
    pub graphify_installed: bool,
    pub research_graph_nodes: usize,
    pub observed_events: usize,
    pub cua_driver: String,
    pub cua_enabled: bool,
}

#[tauri::command]
async fn get_subsystem_status(state: State<'_, AppState>) -> Result<SubsystemStatus, String> {
    let hindsight_reachable = state.memory.health_check().await;
    let research_graph_nodes = state.graph.lock().map(|g| g.node_count()).unwrap_or(0);
    let observed_events = state.observer.lock().map(|o| o.event_count()).unwrap_or(0);

    Ok(SubsystemStatus {
        hindsight_reachable,
        hindsight_url: state.memory.base_url().to_string(),
        graphify_installed: state.graphify.is_installed(),
        research_graph_nodes,
        observed_events,
        cua_driver: state.cua.driver_name().to_string(),
        cua_enabled: state.security.cua_enabled,
    })
}

#[tauri::command]
fn get_work_insights(state: State<'_, AppState>) -> Result<Vec<WorkInsight>, String> {
    let obs = state
        .observer
        .lock()
        .map_err(|_| "failed to lock work observer".to_string())?;
    Ok(obs.analyze_insights(2))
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
    let memory = HindsightClient::new(config.memory.hindsight_url);
    let graphify = GraphifyCli::new(
        std::env::var("GRAPHIFY_BIN").unwrap_or_else(|_| "graphify".to_string()),
    );

    tauri::Builder::default()
        .manage(AppState {
            runtime: Mutex::new(runtime),
            history: Mutex::new(Vec::new()),
            graph: Mutex::new(ResearchGraph::new()),
            observer: Mutex::new(WorkObserver::new()),
            security,
            gemini,
            research: ResearchEngine::default(),
            memory,
            graphify,
            cua: GuardedCuaExecutor::new(DryRunCuaDriver),
            live_model: config.gemini.live_model,
            preserve_technical_terms: config.language.preserve_technical_terms,
        })
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                if let (Ok(Some(monitor)), Ok(win_size)) =
                    (window.primary_monitor(), window.outer_size())
                {
                    let screen = monitor.size();
                    let right_margin = 24u32;
                    let bottom_margin = 64u32;
                    let x = screen
                        .width
                        .saturating_sub(win_size.width + right_margin) as i32;
                    let y = screen
                        .height
                        .saturating_sub(win_size.height + bottom_margin) as i32;
                    let _ = window.set_position(PhysicalPosition::new(x, y));
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_runtime_snapshot,
            get_gemini_status,
            get_live_voice_info,
            get_subsystem_status,
            get_work_insights,
            set_maya_state,
            activate_maya_background,
            pause_maya,
            resume_maya,
            set_language_mode,
            trigger_emergency_stop,
            clear_chat_history,
            chat_with_maya,
            run_deep_research,
        ])
        .run(tauri::generate_context!())
        .expect("Maya failed to start");
}

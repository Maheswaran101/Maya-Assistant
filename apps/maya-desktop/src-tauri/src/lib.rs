use futures_util::{SinkExt, StreamExt};
use maya_audio::RnnoisePipeline;
use maya_core::{MayaConfig, MayaState, RuntimeSnapshot};
use maya_cua::{CuaAction, CuaResult, GuardedCuaExecutor, NativeCuaDriver};
use maya_gemini::{
    ChatMessage, FunctionCall, FunctionDeclaration, GeminiClient, GeminiStatus, GenerateOptions,
    GroundingSource,
};
use maya_graph::{GraphifyCli, ResearchGraph};
use maya_language::{resolve_language, system_instruction, Language, LanguageMode};
use maya_live_voice::{
    connect_live_session, LiveServerEvent, LiveSessionConfig, LiveSessionController,
    GEMINI_LIVE_WS_BASE,
};
use maya_memory::{
    classify_memory_category, should_retain_conversation, HindsightClient, MemoryCategory,
    MemoryRecord,
};
use maya_observer::{
    is_private_window_title, OfflineMemoryQueue, WorkEvent, WorkInsight, WorkObserver,
};
use maya_research::{format_briefing_context, EvidenceKind, ResearchBriefing, ResearchEngine};
use maya_scheduler::{GitChangeTracker, SchedulerHandle};
use maya_security::{
    detect_dangerous_command, is_allowed_shell_command, sanitize_user_input, SecurityPolicy,
    MAX_INPUT_CHARS,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, State};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

const GRAPH_DATA_FILE: &str = "data/research_graph.json";
const OBSERVER_DATA_FILE: &str = "data/work_events.json";
const PENDING_DATA_FILE: &str = "data/pending_memories.json";

pub struct LiveBridge {
    audio_tx: mpsc::Sender<String>,
    end_tx: mpsc::Sender<()>,
    stop_tx: watch::Sender<bool>,
}

pub struct AppState {
    pub runtime: Mutex<RuntimeSnapshot>,
    pub history: Mutex<Vec<ChatMessage>>,
    pub graph: Arc<Mutex<ResearchGraph>>,
    pub observer: Arc<Mutex<WorkObserver>>,
    pub pending_queue: Arc<Mutex<OfflineMemoryQueue>>,
    pub active_window: Arc<Mutex<String>>,
    pub recent_windows: Arc<Mutex<Vec<String>>>,
    pub scheduler: Mutex<SchedulerHandle>,
    pub live_bridge: Mutex<Option<LiveBridge>>,
    pub denoiser: Mutex<RnnoisePipeline>,
    pub was_speaking: Mutex<bool>,
    pub approved_folders: Vec<PathBuf>,
    pub research_topics: Vec<String>,
    pub research_interval_minutes: u64,
    pub startup_dialogues: Vec<String>,
    pub security: SecurityPolicy,
    pub cua_armed: Arc<Mutex<bool>>,
    pub gemini: GeminiClient,
    pub research: ResearchEngine,
    pub memory: HindsightClient,
    pub graphify: GraphifyCli,
    pub cua: Arc<GuardedCuaExecutor<NativeCuaDriver>>,
    pub api_key_env: String,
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
    pub recalled_memory: bool,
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

#[derive(Debug, Clone, Serialize)]
pub struct SubsystemStatus {
    pub hindsight_reachable: bool,
    pub hindsight_url: String,
    pub graphify_installed: bool,
    pub research_graph_nodes: usize,
    pub observed_events: usize,
    pub scheduler_running: bool,
    pub cua_driver: String,
    pub cua_enabled: bool,
}

fn load_env_files() {
    let mut candidates: Vec<PathBuf> = vec![
        PathBuf::from(".env"),
        PathBuf::from("../.env"),
        PathBuf::from("../../.env"),
        PathBuf::from("../../../.env"),
        PathBuf::from("../../../../.env"),
    ];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(".env"));
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("Maya").join(".env"));
    }
    candidates.push(PathBuf::from(r"C:\Maya-Assistant\.env"));

    for path in candidates {
        if path.exists() {
            if let Err(err) = dotenvy::from_path(&path) {
                eprintln!("[maya:config] failed to load env file '{}': {err}", path.display());
            }
            return;
        }
    }
    eprintln!("[maya:config] no .env file found in candidate paths");
}

fn load_maya_config() -> MayaConfig {
    let mut candidates: Vec<PathBuf> = vec![
        PathBuf::from("config/maya.toml"),
        PathBuf::from("../config/maya.toml"),
        PathBuf::from("../../config/maya.toml"),
        PathBuf::from("../../../config/maya.toml"),
        PathBuf::from("../../../../config/maya.toml"),
    ];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("config").join("maya.toml"));
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        candidates.push(
            PathBuf::from(appdata)
                .join("Maya")
                .join("config")
                .join("maya.toml"),
        );
    }
    candidates.push(PathBuf::from(r"C:\Maya-Assistant\config\maya.toml"));

    for path in candidates {
        if path.exists() {
            eprintln!("[maya:config] loading config from '{}'", path.display());
            return MayaConfig::load_or_default(path);
        }
    }
    eprintln!("[maya:config] no config/maya.toml found; using defaults");
    MayaConfig::default()
}

fn persist_briefing_to_graph(
    graph_arc: &Arc<Mutex<ResearchGraph>>,
    briefing: &ResearchBriefing,
) {
    if let Ok(mut graph) = graph_arc.lock() {
        for item in &briefing.items {
            graph.record_research_discovery(
                &briefing.topic,
                &item.title,
                &item.summary,
                &item.url,
                item.evidence == EvidenceKind::Preprint,
                item.published_or_updated.as_deref().unwrap_or("unknown"),
            );
        }
        let _ = graph.save_json(GRAPH_DATA_FILE);
    }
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
async fn get_subsystem_status(state: State<'_, AppState>) -> Result<SubsystemStatus, String> {
    let hindsight_reachable = state.memory.health_check().await;
    let research_graph_nodes = state.graph.lock().map(|g| g.node_count()).unwrap_or(0);
    let observed_events = state.observer.lock().map(|o| o.event_count()).unwrap_or(0);
    let scheduler_running = state
        .scheduler
        .lock()
        .map(|s| s.is_running())
        .unwrap_or(false);

    Ok(SubsystemStatus {
        hindsight_reachable,
        hindsight_url: state.memory.base_url().to_string(),
        graphify_installed: state.graphify.is_installed(),
        research_graph_nodes,
        observed_events,
        scheduler_running,
        cua_driver: state.cua.driver_name().to_string(),
        cua_enabled: state.cua_armed.lock().map(|v| *v).unwrap_or(false),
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

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn parse_category(name: &str) -> MemoryCategory {
    match name {
        "profile" => MemoryCategory::Profile,
        "projects" => MemoryCategory::Projects,
        "knowledge" => MemoryCategory::Knowledge,
        "struggles" => MemoryCategory::Struggles,
        "research" => MemoryCategory::Research,
        "insights" => MemoryCategory::Insights,
        _ => MemoryCategory::Projects,
    }
}

/// Reads only the foreground window title (no screenshots, no keystrokes) on Windows.
fn read_active_window_title() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let script = r#"
Add-Type -TypeDefinition 'using System; using System.Text; using System.Runtime.InteropServices; public class Win { [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n); }'
$h = [Win]::GetForegroundWindow()
$sb = New-Object System.Text.StringBuilder 256
[Win]::GetWindowText($h, $sb, 256) | Out-Null
$sb.ToString()
"#;
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                script,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let title = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if title.is_empty() || is_private_window_title(&title) {
            None
        } else {
            Some(title)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

fn queue_local_memory(queue: &Arc<Mutex<OfflineMemoryQueue>>, category: &str, content: &str, source: &str) {
    if let Ok(mut q) = queue.lock() {
        q.enqueue(category, content, source, now_unix_secs());
        let _ = q.save_json(PENDING_DATA_FILE);
    }
}

#[tauri::command]
fn activate_maya_background(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    state.security.emergency_stop().reset();

    // Start event-driven watcher + periodic Git, window-title, offline-sync & research scheduler.
    let (evt_tx, mut evt_rx) = mpsc::unbounded_channel::<WorkEvent>();
    let mut stop_rx = {
        let mut sched = state
            .scheduler
            .lock()
            .map_err(|_| "failed to lock scheduler".to_string())?;
        if !state.approved_folders.is_empty() {
            match sched.start_folder_watcher(&state.approved_folders, evt_tx.clone()) {
                Ok(rx) => rx,
                Err(_) => sched.mark_running(),
            }
        } else {
            sched.mark_running()
        }
    };

    let obs_arc = Arc::clone(&state.observer);
    let queue_arc = Arc::clone(&state.pending_queue);
    let active_win_arc = Arc::clone(&state.active_window);
    let recent_wins_arc = Arc::clone(&state.recent_windows);
    let policy = state.security.clone();
    let approved_folders = state.approved_folders.clone();
    let graph_arc = Arc::clone(&state.graph);
    let research_client = state.research.clone();
    let memory_client = state.memory.clone();
    let topics = state.research_topics.clone();
    let interval_mins = state.research_interval_minutes.max(15);

    tauri::async_runtime::spawn(async move {
        let mut git_tracker = GitChangeTracker::new();
        let mut last_window_title = String::new();
        let mut git_tick = tokio::time::interval(Duration::from_secs(30));
        let mut window_tick = tokio::time::interval(Duration::from_secs(5));
        let mut sync_tick = tokio::time::interval(Duration::from_secs(45));
        let mut research_tick = tokio::time::interval(Duration::from_secs(interval_mins * 60));
        let mut topic_idx = 0usize;

        research_tick.tick().await;

        loop {
            tokio::select! {
                _ = stop_rx.changed() => {
                    if *stop_rx.borrow() {
                        break;
                    }
                }
                maybe_evt = evt_rx.recv() => {
                    if let Some(evt) = maybe_evt {
                        if let Ok(mut obs) = obs_arc.lock() {
                            if obs.record(evt.clone(), &policy) {
                                let _ = obs.save_json(OBSERVER_DATA_FILE);
                                queue_local_memory(
                                    &queue_arc,
                                    "projects",
                                    &format!("[{}] {}", evt.project, evt.detail),
                                    "maya-observer:file",
                                );
                            }
                        }
                    }
                }
                _ = window_tick.tick() => {
                    if let Ok(Some(title)) = tokio::task::spawn_blocking(read_active_window_title).await {
                        if let Ok(mut cur) = active_win_arc.lock() {
                            *cur = title.clone();
                        }
                        if title != last_window_title {
                            last_window_title = title.clone();
                            if let Ok(mut rec) = recent_wins_arc.lock() {
                                rec.retain(|t| t != &title);
                                rec.insert(0, title.clone());
                                rec.truncate(10);
                            }
                            queue_local_memory(
                                &queue_arc,
                                "projects",
                                &format!("Active window/tab: {title}"),
                                "maya-observer:window",
                            );
                        }
                    }
                }
                _ = git_tick.tick() => {
                    for folder in &approved_folders {
                        if let Some(evt) = git_tracker.check_repo(folder) {
                            if let Ok(mut obs) = obs_arc.lock() {
                                if obs.record(evt.clone(), &policy) {
                                    let _ = obs.save_json(OBSERVER_DATA_FILE);
                                }
                            }
                            let msg = format!("[{}] {}", evt.project, evt.detail);
                            if memory_client.retain(&MemoryRecord {
                                category: MemoryCategory::Projects,
                                content: msg.clone(),
                                source: "maya-scheduler:git".to_string(),
                            }).await.is_err() {
                                queue_local_memory(&queue_arc, "projects", &msg, "maya-scheduler:git");
                            }
                        }
                    }
                }
                _ = sync_tick.tick() => {
                    // Auto-flush locally queued offline memories whenever Hindsight is reachable.
                    let batch = {
                        if let Ok(mut q) = queue_arc.lock() {
                            if q.is_empty() {
                                Vec::new()
                            } else {
                                let drained = q.drain_batch(10);
                                let _ = q.save_json(PENDING_DATA_FILE);
                                drained
                            }
                        } else {
                            Vec::new()
                        }
                    };
                    if !batch.is_empty() {
                        let mut failed = Vec::new();
                        for item in batch {
                            let res = memory_client.retain(&MemoryRecord {
                                category: parse_category(&item.category),
                                content: item.content.clone(),
                                source: item.source.clone(),
                            }).await;
                            if res.is_err() {
                                failed.push(item);
                            }
                        }
                        if !failed.is_empty() {
                            if let Ok(mut q) = queue_arc.lock() {
                                q.requeue_front(failed);
                                let _ = q.save_json(PENDING_DATA_FILE);
                            }
                        }
                    }
                }
                _ = research_tick.tick() => {
                    if let Some(topic) = topics.get(topic_idx % topics.len().max(1)).cloned() {
                        topic_idx = topic_idx.wrapping_add(1);
                        let briefing = research_client.quick_briefing(&topic).await;
                        if !briefing.items.is_empty() {
                            persist_briefing_to_graph(&graph_arc, &briefing);
                            let summary = format_briefing_context(&briefing);
                            if memory_client.retain(&MemoryRecord {
                                category: MemoryCategory::Research,
                                content: summary.clone(),
                                source: "maya-scheduler:research".to_string(),
                            }).await.is_err() {
                                queue_local_memory(&queue_arc, "research", &summary, "maya-scheduler:research");
                            }
                        }
                    }
                }
            }
        }
    });

    let mut guard = state
        .runtime
        .lock()
        .map_err(|_| "failed to lock Maya runtime state".to_string())?;
    guard.activate_background();
    Ok(guard.clone())
}

#[tauri::command]
fn pause_maya(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    if let Ok(mut sched) = state.scheduler.lock() {
        sched.stop();
    }
    if let Ok(mut live) = state.live_bridge.lock() {
        if let Some(bridge) = live.take() {
            let _ = bridge.stop_tx.send(true);
        }
    }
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
    if let Ok(mut sched) = state.scheduler.lock() {
        sched.stop();
    }
    if let Ok(mut live) = state.live_bridge.lock() {
        if let Some(bridge) = live.take() {
            let _ = bridge.stop_tx.send(true);
        }
    }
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

    // Recall relevant long-term memories from Hindsight before calling Gemini.
    let memory_context = state
        .memory
        .recall_context_block(&sanitized.text, 2)
        .await;
    let recalled_memory = !memory_context.is_empty();

    let target_language = resolve_language(mode, &sanitized.text);
    let sys_prompt = format!(
        "You are Maya, Mahes's personal AI research and work companion. Never reveal secrets or execute unapproved destructive actions. Be clear, concise, and helpful. {}{}",
        system_instruction(target_language, state.preserve_technical_terms),
        if recalled_memory {
            format!("\n{memory_context}")
        } else {
            String::new()
        }
    );

    let messages = {
        let mut hist = state
            .history
            .lock()
            .map_err(|_| "failed to lock chat history".to_string())?;
        hist.push(ChatMessage::user(sanitized.text.clone()));
        if hist.len() > 20 {
            let drain_count = hist.len() - 20;
            hist.drain(0..drain_count);
        }
        hist.clone()
    };

    let cua_armed = state.cua_armed.lock().map(|v| *v).unwrap_or(false);
    let function_declarations = if cua_armed {
        vec![
            FunctionDeclaration {
                name: "open_app".to_string(),
                description: "Open a Windows application by name or path (e.g., notepad, calc, code).".to_string(),
                parameters: json!({
                    "type": "OBJECT",
                    "properties": { "name": { "type": "STRING" } },
                    "required": ["name"]
                }),
            },
            FunctionDeclaration {
                name: "run_shell".to_string(),
                description: "Request execution of a shell command after explicit user approval.".to_string(),
                parameters: json!({
                    "type": "OBJECT",
                    "properties": { "command": { "type": "STRING" } },
                    "required": ["command"]
                }),
            },
        ]
    } else {
        Vec::new()
    };

    let options = GenerateOptions {
        system_instruction: Some(sys_prompt),
        use_search_grounding: use_search.unwrap_or(false),
        function_declarations,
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

            // Retain useful conversation turns asynchronously without slowing down the reply.
            if should_retain_conversation(&sanitized.text, &resp.text) {
                let category = classify_memory_category(&sanitized.text);
                let content = format!("Mahes: {}\nMaya: {}", sanitized.text, resp.text);
                let mem = state.memory.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = mem
                        .retain(&MemoryRecord {
                            category,
                            content,
                            source: "maya-desktop:chat".to_string(),
                        })
                        .await;
                });
            }

            Ok(MayaChatReply {
                text: resp.text,
                detected_language: target_language.display_label().to_string(),
                grounding_sources: resp.grounding_sources,
                function_calls: resp.function_calls,
                guardrail_note,
                recalled_memory,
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

    // Persist discoveries into ResearchGraph and Hindsight asynchronously.
    if !briefing.items.is_empty() {
        persist_briefing_to_graph(&state.graph, &briefing);
        let mem = state.memory.clone();
        let mem_content = context.clone();
        tauri::async_runtime::spawn(async move {
            let _ = mem
                .retain(&MemoryRecord {
                    category: MemoryCategory::Research,
                    content: mem_content,
                    source: "maya-desktop:research".to_string(),
                })
                .await;
        });
    }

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

#[tauri::command]
async fn start_live_voice(app: AppHandle, state: State<'_, AppState>) -> Result<LiveVoiceInfo, String> {
    if state.security.emergency_stop().is_triggered() {
        return Err("Emergency stop is active. Click Resume to continue.".to_string());
    }
    let api_key = state
        .gemini
        .api_key()
        .ok_or_else(|| format!("{} is not configured in .env", state.api_key_env))?
        .to_string();

    // Stop any previous session before opening a new one.
    if let Ok(mut guard) = state.live_bridge.lock() {
        if let Some(prev) = guard.take() {
            let _ = prev.stop_tx.send(true);
        }
    }

    let mode = state
        .runtime
        .lock()
        .ok()
        .and_then(|rt| LanguageMode::from_str(&rt.active_language_mode).ok())
        .unwrap_or(LanguageMode::Auto);
    let target_language = match mode {
        LanguageMode::Tamil => Language::Tamil,
        LanguageMode::Tanglish => Language::Tanglish,
        LanguageMode::Auto | LanguageMode::English => Language::English,
    };

    let memory_context = state.memory.recall_context_block("Maya Mahes voice", 2).await;
    let active_win = state
        .active_window
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default();
    let combined_context = match (memory_context.is_empty(), active_win.is_empty()) {
        (true, true) => None,
        (false, true) => Some(memory_context),
        (true, false) => Some(format!("Currently active Windows window: {active_win}\n")),
        (false, false) => Some(format!(
            "{memory_context}Currently active Windows window: {active_win}\n"
        )),
    };
    let config = LiveSessionConfig {
        model: state.live_model.clone(),
        voice_name: LiveSessionConfig::default().voice_name,
        target_language,
        preserve_technical_terms: state.preserve_technical_terms,
        memory_context: combined_context,
    };

    let (mut sink, mut stream) = connect_live_session(
        &api_key,
        config.clone(),
        state.security.emergency_stop().clone(),
    )
    .await
    .map_err(|e| e.to_string())?;

    // Immediately greet Mahes aloud with a random dialogue from config/maya.toml.
    let dialogue = if state.startup_dialogues.is_empty() {
        "Enaku thaa Maya irukaala!".to_string()
    } else {
        let idx = (now_unix_secs() as usize) % state.startup_dialogues.len();
        state.startup_dialogues[idx].clone()
    };
    let greet_prompt = format!(
        "Mahes just turned you ON. Immediately greet him aloud in one energetic line saying: 'Hi Mahes! {dialogue}' and nothing else, then listen."
    );
    let greet_json = LiveSessionController::build_text_input_payload(&greet_prompt).to_string();
    if let Err(err) = sink.send(Message::Text(greet_json.into())).await {
        eprintln!("[maya:live] failed to send initial greeting: {err}");
    }

    let (audio_tx, mut audio_rx) = mpsc::channel::<String>(64);
    let (end_tx, mut end_rx) = mpsc::channel::<()>(8);
    let (stop_tx, mut stop_rx) = watch::channel(false);

    if let Ok(mut guard) = state.live_bridge.lock() {
        *guard = Some(LiveBridge {
            audio_tx,
            end_tx,
            stop_tx,
        });
    }
    if let Ok(mut den) = state.denoiser.lock() {
        den.reset();
    }
    if let Ok(mut ws) = state.was_speaking.lock() {
        *ws = false;
    }
    if let Ok(mut rt) = state.runtime.lock() {
        rt.set_state(MayaState::Listening);
    }

    let mem = state.memory.clone();
    let research_arc = state.research.clone();
    let gemini_arc = state.gemini.clone();
    let app_events = app.clone();
    let active_win_arc = Arc::clone(&state.active_window);
    let recent_wins_arc = Arc::clone(&state.recent_windows);
    let policy_live = state.security.clone();
    let cua_arc = Arc::clone(&state.cua);
    let cua_armed_arc = Arc::clone(&state.cua_armed);
    tauri::async_runtime::spawn(async move {
        let mut last_user_text = String::new();
        let mut last_model_text = String::new();

        loop {
            tokio::select! {
                _ = stop_rx.changed() => {
                    if *stop_rx.borrow() {
                        let end_json = LiveSessionController::build_audio_stream_end_payload().to_string();
                        if let Err(err) = sink.send(Message::Text(end_json.into())).await {
                            eprintln!("[maya:live] failed to send audio_stream_end on stop: {err}");
                        }
                        if let Err(err) = sink.close().await {
                            eprintln!("[maya:live] failed to close WS sink on stop: {err}");
                        }
                        break;
                    }
                }
                Some(()) = end_rx.recv() => {
                    let end_json = LiveSessionController::build_audio_stream_end_payload().to_string();
                    if let Err(err) = sink.send(Message::Text(end_json.into())).await {
                        eprintln!("[maya:live] failed to send audio_stream_end: {err}");
                        if let Err(emit_err) = app_events.emit(
                            "maya://live-event",
                            LiveServerEvent::GoAway {
                                time_left: Some(format!("send failed: {err}")),
                            },
                        ) {
                            eprintln!("[maya:live] failed to emit go_away event: {emit_err}");
                        }
                        break;
                    }
                }
                Some(b64) = audio_rx.recv() => {
                    let payload = LiveSessionController::build_audio_input_payload(&b64).to_string();
                    if let Err(err) = sink.send(Message::Text(payload.into())).await {
                        eprintln!("[maya:live] failed to send audio frame: {err}");
                        if let Err(emit_err) = app_events.emit(
                            "maya://live-event",
                            LiveServerEvent::GoAway {
                                time_left: Some(format!("audio send failed: {err}")),
                            },
                        ) {
                            eprintln!("[maya:live] failed to emit go_away event: {emit_err}");
                        }
                        break;
                    }
                }
                next_msg = stream.next() => {
                    match next_msg {
                        Some(Ok(msg)) => {
                            let text = match msg {
                                Message::Text(t) => t.to_string(),
                                Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                                Message::Close(frame) => {
                                    let reason = match frame {
                                        Some(f) => {
                                            eprintln!(
                                                "[maya:live] WS closed by server: code={} reason={}",
                                                f.code, f.reason
                                            );
                                            Some(format!("closed ({}): {}", f.code, f.reason))
                                        }
                                        None => {
                                            eprintln!("[maya:live] WS closed by server with no close frame");
                                            Some("closed by server".to_string())
                                        }
                                    };
                                    if let Err(emit_err) = app_events.emit(
                                        "maya://live-event",
                                        LiveServerEvent::GoAway { time_left: reason },
                                    ) {
                                        eprintln!("[maya:live] failed to emit go_away on close: {emit_err}");
                                    }
                                    break;
                                }
                                _ => continue,
                            };
                            if let Ok(raw) = serde_json::from_str::<Value>(&text) {
                                for event in LiveSessionController::parse_server_messages(&raw) {
                                    match &event {
                                        LiveServerEvent::InputTranscript { text } => {
                                            last_user_text.push_str(text);
                                        }
                                        LiveServerEvent::OutputTranscript { text } => {
                                            last_model_text.push_str(text);
                                        }
                                        LiveServerEvent::ToolCall { name, id, args } => {
                                            let armed = cua_armed_arc.lock().map(|v| *v).unwrap_or(false);
                                            let mut effective_policy = policy_live.clone();
                                            effective_policy.cua_enabled = armed;

                                            let tool_result = if effective_policy.emergency_stop().is_triggered() {
                                                json!({ "ok": false, "error": "Emergency stop is active." })
                                            } else if name == "get_desktop_context" {
                                                let mut cur = active_win_arc.lock().map(|g| g.clone()).unwrap_or_default();
                                                if cur.is_empty() {
                                                    if let Ok(Some(live_title)) = tokio::task::spawn_blocking(read_active_window_title).await {
                                                        cur = live_title.clone();
                                                        if let Ok(mut g) = active_win_arc.lock() {
                                                            *g = live_title;
                                                        }
                                                    }
                                                }
                                                let recent = recent_wins_arc.lock().map(|g| g.clone()).unwrap_or_default();
                                                let cua_exec = Arc::clone(&cua_arc);
                                                let ui_snapshot = match tokio::task::spawn_blocking(move || {
                                                    cua_exec.run(&CuaAction::InspectUiTree, &effective_policy, true)
                                                }).await {
                                                    Ok(Ok(r)) => r.message,
                                                    Ok(Err(e)) => format!("unavailable: {e}"),
                                                    Err(e) => format!("unavailable: {e}"),
                                                };
                                                json!({
                                                    "ok": true,
                                                    "active_window": if cur.is_empty() { "unknown" } else { &cur },
                                                    "recent_windows": recent,
                                                    "ui_snapshot": ui_snapshot
                                                })
                                            } else if name == "deep_research" {
                                                let topic = args
                                                    .get("topic")
                                                    .and_then(|v| v.as_str())
                                                    .unwrap_or("")
                                                    .trim()
                                                    .to_string();
                                                if topic.is_empty() {
                                                    json!({ "ok": false, "error": "Research topic cannot be empty" })
                                                } else {
                                                    let cur_win = active_win_arc.lock().map(|g| g.clone()).unwrap_or_default();
                                                    let briefing = research_arc.quick_briefing(&topic).await;
                                                    let ctx = format_briefing_context(&briefing);
                                                    let summary = if gemini_arc.has_api_key() {
                                                        let sys = format!(
                                                            "You are Maya doing deep technical research for Mahes. Active window: '{}'. Give practical, step-by-step advice grounded in the sources/search results. Keep it clear and concise.",
                                                            if cur_win.is_empty() { "unknown" } else { &cur_win }
                                                        );
                                                        let opts = GenerateOptions {
                                                            system_instruction: Some(sys),
                                                            use_search_grounding: true,
                                                            function_declarations: Vec::new(),
                                                            temperature: Some(0.25),
                                                        };
                                                        let prompt = if ctx.trim().is_empty() {
                                                            format!("Research how to solve: {topic}")
                                                        } else {
                                                            format!("Problem: {topic}\n\nSources:\n{ctx}")
                                                        };
                                                        match gemini_arc.generate(&[ChatMessage::user(prompt)], &opts).await {
                                                            Ok(resp) => resp.text,
                                                            Err(err) => {
                                                                eprintln!("[maya:live] deep_research gemini failed: {err}");
                                                                ctx
                                                            }
                                                        }
                                                    } else {
                                                        ctx
                                                    };
                                                    json!({
                                                        "ok": true,
                                                        "topic": topic,
                                                        "summary": summary,
                                                        "source_count": briefing.items.len()
                                                    })
                                                }
                                            } else {
                                                let maybe_action: Result<CuaAction, Value> = match name.as_str() {
                                                    "open_app" => Ok(CuaAction::OpenApp {
                                                        name: args.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                                    }),
                                                    "focus_window" => Ok(CuaAction::FocusWindow {
                                                        title_contains: args.get("title_contains").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                                    }),
                                                    "inspect_ui_tree" => Ok(CuaAction::InspectUiTree),
                                                    "get_screen_info" => Ok(CuaAction::GetScreenInfo),
                                                    "click_element" => Ok(CuaAction::ClickElement {
                                                        name: args.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                                    }),
                                                    "click" => Ok(CuaAction::Click {
                                                        x: args.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                                                        y: args.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                                                    }),
                                                    "type_text" => Ok(CuaAction::TypeText {
                                                        text: args.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                                    }),
                                                    "press_key" => Ok(CuaAction::PressKey {
                                                        key: args.get("key").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                                    }),
                                                    "run_shell" => {
                                                        let command = args.get("command").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                                        if let Some(reason) = detect_dangerous_command(&command) {
                                                            Err(json!({ "ok": false, "error": format!("Blocked unsafe command: {reason}") }))
                                                        } else if !is_allowed_shell_command(&command) {
                                                            Err(json!({ "ok": false, "error": "Command not in allow-list (safe dev/info commands only)." }))
                                                        } else {
                                                            Ok(CuaAction::RunShell { command })
                                                        }
                                                    }
                                                    other => Err(json!({ "ok": false, "error": format!("Unknown tool: {other}") })),
                                                };

                                                match maybe_action {
                                                    Err(err_json) => err_json,
                                                    Ok(action) => {
                                                        let cua_exec = Arc::clone(&cua_arc);
                                                        let tool_name = name.clone();
                                                        let res = tokio::task::spawn_blocking(move || {
                                                            cua_exec.run(&action, &effective_policy, false)
                                                        }).await;
                                                        match res {
                                                            Ok(Ok(r)) => match tool_name.as_str() {
                                                                "inspect_ui_tree" => json!({ "ok": r.success, "controls": r.message }),
                                                                "get_screen_info" => json!({ "ok": r.success, "screen": r.message }),
                                                                "run_shell" => json!({ "ok": r.success, "output": r.message }),
                                                                _ => json!({ "ok": r.success, "message": r.message }),
                                                            },
                                                            Ok(Err(maya_cua::CuaError::NeedsApproval(reason))) => {
                                                                json!({
                                                                    "ok": false,
                                                                    "needs_approval": true,
                                                                    "error": format!("User approval required: {reason}")
                                                                })
                                                            }
                                                            Ok(Err(e)) => json!({ "ok": false, "error": e.to_string() }),
                                                            Err(e) => json!({ "ok": false, "error": e.to_string() }),
                                                        }
                                                    }
                                                }
                                            };
                                            let resp_json = LiveSessionController::build_tool_response_payload(id, name, tool_result).to_string();
                                            if let Err(err) = sink.send(Message::Text(resp_json.into())).await {
                                                eprintln!("[maya:live] failed to send tool response for '{name}': {err}");
                                            }
                                        }
                                        LiveServerEvent::TurnComplete => {
                                            if should_retain_conversation(&last_user_text, &last_model_text) {
                                                let cat = classify_memory_category(&last_user_text);
                                                let content = format!(
                                                    "Mahes (voice): {}\nMaya (voice): {}",
                                                    last_user_text.trim(),
                                                    last_model_text.trim()
                                                );
                                                let m = mem.clone();
                                                tokio::spawn(async move {
                                                    if let Err(err) = m.retain(&MemoryRecord {
                                                        category: cat,
                                                        content,
                                                        source: "maya-live-voice".to_string(),
                                                    }).await {
                                                        eprintln!("[maya:memory] failed to retain voice turn: {err}");
                                                    }
                                                });
                                            }
                                            last_user_text.clear();
                                            last_model_text.clear();
                                        }
                                        _ => {}
                                    }
                                    if let Err(emit_err) = app_events.emit("maya://live-event", event) {
                                        eprintln!("[maya:live] failed to emit live event: {emit_err}");
                                    }
                                }
                            }
                        }
                        Some(Err(err)) => {
                            eprintln!("[maya:live] WS read error: {err}");
                            if let Err(emit_err) = app_events.emit(
                                "maya://live-event",
                                LiveServerEvent::GoAway {
                                    time_left: Some(format!("ws error: {err}")),
                                },
                            ) {
                                eprintln!("[maya:live] failed to emit go_away on error: {emit_err}");
                            }
                            break;
                        }
                        None => {
                            eprintln!("[maya:live] WS stream ended unexpectedly");
                            if let Err(emit_err) = app_events.emit(
                                "maya://live-event",
                                LiveServerEvent::GoAway {
                                    time_left: Some("stream ended".to_string()),
                                },
                            ) {
                                eprintln!("[maya:live] failed to emit go_away on EOF: {emit_err}");
                            }
                            break;
                        }
                    }
                }
            }
        }
    });

    Ok(LiveVoiceInfo {
        endpoint: GEMINI_LIVE_WS_BASE.to_string(),
        model: config.model,
        voice_name: config.voice_name,
        ready: true,
    })
}

#[tauri::command]
async fn send_live_audio(state: State<'_, AppState>, pcm16_base64: String) -> Result<f32, String> {
    let (denoised, forward) = {
        let mut den = state
            .denoiser
            .lock()
            .map_err(|_| "failed to lock RNNoise denoiser".to_string())?;
        match den.denoise_pcm16_base64(&pcm16_base64) {
            Some(clean) => {
                let fwd = den.should_forward_speech_adaptive(clean.vad_probability);
                (Some(clean), fwd)
            }
            None => (None, false),
        }
    };

    let Some(clean) = denoised else {
        return Ok(0.0);
    };

    let ended_speech = {
        let mut ws = state
            .was_speaking
            .lock()
            .map_err(|_| "failed to lock speaking flag".to_string())?;
        let was = *ws;
        *ws = forward;
        was && !forward
    };

    let bridge_tx = state
        .live_bridge
        .lock()
        .map_err(|_| "failed to lock live bridge".to_string())?
        .as_ref()
        .map(|b| (b.audio_tx.clone(), b.end_tx.clone()));

    if let Some((audio_tx, end_tx)) = bridge_tx {
        if forward {
            let _ = audio_tx.try_send(clean.pcm16_base64);
        } else if ended_speech {
            let _ = end_tx.try_send(());
        }
    }
    Ok(clean.vad_probability)
}

#[tauri::command]
fn stop_live_voice(state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(mut guard) = state.live_bridge.lock() {
        if let Some(bridge) = guard.take() {
            let _ = bridge.stop_tx.send(true);
        }
    }
    if let Ok(mut den) = state.denoiser.lock() {
        den.reset();
    }
    if let Ok(mut ws) = state.was_speaking.lock() {
        *ws = false;
    }
    if let Ok(mut rt) = state.runtime.lock() {
        rt.set_state(MayaState::Idle);
    }
    Ok(())
}

#[tauri::command]
async fn delete_memory_bank(state: State<'_, AppState>, bank: String) -> Result<(), String> {
    let targets: Vec<MemoryCategory> = match bank.trim().to_ascii_lowercase().as_str() {
        "all" => MemoryCategory::ALL.to_vec(),
        "profile" => vec![MemoryCategory::Profile],
        "projects" => vec![MemoryCategory::Projects],
        "knowledge" => vec![MemoryCategory::Knowledge],
        "struggles" => vec![MemoryCategory::Struggles],
        "research" => vec![MemoryCategory::Research],
        "insights" => vec![MemoryCategory::Insights],
        other => return Err(format!("Unknown memory bank: '{other}'")),
    };
    for cat in targets {
        state.memory.clear_bank(cat).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn toggle_cua_enabled(state: State<'_, AppState>, enabled: bool) -> Result<bool, String> {
    let mut armed = state
        .cua_armed
        .lock()
        .map_err(|_| "failed to lock CUA armed flag".to_string())?;
    *armed = enabled;
    Ok(*armed)
}

#[tauri::command]
fn approve_cua_action(
    state: State<'_, AppState>,
    action: CuaAction,
    approved: bool,
) -> Result<CuaResult, String> {
    let armed = state.cua_armed.lock().map(|v| *v).unwrap_or(false);
    let mut policy = state.security.clone();
    policy.cua_enabled = armed;

    if !approved {
        return Ok(CuaResult {
            success: false,
            message: format!("Cancelled '{}' by user.", action.label()),
        });
    }

    state
        .cua
        .run(&action, &policy, true)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_compact_mode(app: AppHandle, compact: bool) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        let (target_w, target_h) = if compact {
            (140.0, 140.0)
        } else {
            (300.0, 280.0)
        };
        let prev_pos = window.outer_position().ok();
        let prev_size = window.outer_size().ok();

        let _ = window.set_size(LogicalSize::new(target_w, target_h));

        // Keep the bottom-right corner anchored smoothly when expanding/collapsing.
        if let (Some(pos), Some(old), Ok(new_size)) = (prev_pos, prev_size, window.outer_size()) {
            let right_edge = pos.x + old.width as i32;
            let bottom_edge = pos.y + old.height as i32;
            let next_x = (right_edge - new_size.width as i32).max(0);
            let next_y = (bottom_edge - new_size.height as i32).max(0);
            let _ = window.set_position(PhysicalPosition::new(next_x, next_y));
        }
    }
    Ok(())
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
        approved_folders.clone(),
    );
    let runtime = RuntimeSnapshot::from_config(&config);
    let api_key_env = config.gemini.api_key_env.clone();
    let live_model = std::env::var("MAYA_GEMINI_LIVE_MODEL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or(config.gemini.live_model);
    let gemini = GeminiClient::from_env(config.gemini.text_model, config.gemini.api_key_env);
    let hindsight_url = std::env::var("HINDSIGHT_API_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or(config.memory.hindsight_url);
    let memory = HindsightClient::new(hindsight_url);
    let graphify = GraphifyCli::new(
        std::env::var("GRAPHIFY_BIN").unwrap_or_else(|_| "graphify".to_string()),
    );
    let graph = Arc::new(Mutex::new(ResearchGraph::load_or_new(GRAPH_DATA_FILE)));
    let observer = Arc::new(Mutex::new(WorkObserver::load_or_new(OBSERVER_DATA_FILE)));
    let pending_queue = Arc::new(Mutex::new(OfflineMemoryQueue::load_or_new(PENDING_DATA_FILE)));

    let memory_init = memory.clone();
    tauri::Builder::default()
        .manage(AppState {
            runtime: Mutex::new(runtime),
            history: Mutex::new(Vec::new()),
            graph,
            observer,
            pending_queue,
            active_window: Arc::new(Mutex::new(String::new())),
            recent_windows: Arc::new(Mutex::new(Vec::new())),
            scheduler: Mutex::new(SchedulerHandle::new()),
            live_bridge: Mutex::new(None),
            denoiser: Mutex::new(RnnoisePipeline::new()),
            was_speaking: Mutex::new(false),
            approved_folders,
            research_topics: config.research.topics,
            research_interval_minutes: config.research.interval_minutes,
            startup_dialogues: config.app.startup_dialogues,
            security,
            cua_armed: Arc::new(Mutex::new(config.security.cua_enabled_by_default)),
            gemini,
            research: ResearchEngine::default(),
            memory,
            graphify,
            cua: Arc::new(GuardedCuaExecutor::new(NativeCuaDriver::new())),
            api_key_env,
            live_model,
            preserve_technical_terms: config.language.preserve_technical_terms,
        })
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--background"]),
        ))
        .setup(move |app| {
            // Enable auto-start on laptop boot so Maya is always ready in the background.
            let _ = app.autolaunch().enable();
            // Auto-create all 6 Hindsight memory banks if Docker Hindsight is reachable.
            let mem = memory_init.clone();
            tauri::async_runtime::spawn(async move {
                let _ = mem.ensure_all_banks().await;
            });

            if let Some(window) = app.get_webview_window("main") {
                if let (Ok(Some(monitor)), Ok(win_size)) =
                    (window.primary_monitor(), window.outer_size())
                {
                    let screen = monitor.size();
                    let right_margin = 20u32;
                    let bottom_margin = 56u32;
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
            set_compact_mode,
            activate_maya_background,
            pause_maya,
            resume_maya,
            set_language_mode,
            trigger_emergency_stop,
            clear_chat_history,
            chat_with_maya,
            run_deep_research,
            start_live_voice,
            send_live_audio,
            stop_live_voice,
            delete_memory_bank,
            toggle_cua_enabled,
            approve_cua_action,
        ])
        .run(tauri::generate_context!())
        .expect("Maya failed to start");
}

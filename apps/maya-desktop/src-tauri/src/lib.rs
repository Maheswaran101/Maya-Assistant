use maya_core::{MayaConfig, MayaState, RuntimeSnapshot};
use maya_language::LanguageMode;
use maya_security::SecurityPolicy;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;
use tauri::State;

pub struct AppState {
    pub runtime: Mutex<RuntimeSnapshot>,
    pub security: SecurityPolicy,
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let config = MayaConfig::load_or_default("config/maya.toml");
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

    tauri::Builder::default()
        .manage(AppState {
            runtime: Mutex::new(runtime),
            security,
        })
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            get_runtime_snapshot,
            set_maya_state,
            activate_maya_background,
            pause_maya,
            resume_maya,
            set_language_mode,
            trigger_emergency_stop,
        ])
        .run(tauri::generate_context!())
        .expect("Maya failed to start");
}

//! Tauri command handlers. All state mutations go through `Engine`.

use std::sync::Arc;

use tauri::State;

use crate::config::{Accent, AppConfig, Density, Profile, Theme};
use crate::engine::{Engine, Status};
use crate::models::AppModel;
use crate::proxy::models::endpoint;
use crate::proxy::server::default_upstream_client;

type EngineState<'a> = State<'a, Arc<Engine>>;

fn err_str(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
pub fn get_config(state: EngineState<'_>) -> Result<AppConfig, String> {
    Ok(state.config())
}

#[tauri::command]
pub async fn save_profile(
    state: EngineState<'_>,
    profile: Profile,
    key: Option<String>,
) -> Result<AppConfig, String> {
    if let Some(k) = key.as_ref().filter(|k| !k.trim().is_empty()) {
        state.secrets().set(&profile.id, k).map_err(err_str)?;
    }
    let profile_id = profile.id.clone();
    let cfg = state
        .update_config(|cfg| match cfg.profiles.iter_mut().find(|p| p.id == profile_id) {
            Some(existing) => *existing = profile,
            None => cfg.profiles.push(profile),
        })
        .map_err(err_str)?;
    state.restart_proxy_if_running().await.map_err(err_str)?;
    Ok(cfg)
}

#[tauri::command]
pub async fn delete_profile(state: EngineState<'_>, id: String) -> Result<AppConfig, String> {
    let target = id.clone();
    let cfg = state
        .update_config(|cfg| {
            cfg.profiles.retain(|p| p.id != target);
            if cfg.active_profile == target {
                cfg.active_profile = cfg
                    .profiles
                    .first()
                    .map(|p| p.id.clone())
                    .unwrap_or_default();
            }
        })
        .map_err(err_str)?;
    let _ = state.secrets().delete(&id);
    if !cfg.profiles.is_empty() {
        state.restart_proxy_if_running().await.map_err(err_str)?;
    }
    Ok(cfg)
}

#[tauri::command]
pub async fn set_active_profile(state: EngineState<'_>, id: String) -> Result<AppConfig, String> {
    if !state.config().profiles.iter().any(|p| p.id == id) {
        return Err(format!("profile not found: {id}"));
    }
    let cfg = state
        .update_config(|cfg| cfg.active_profile = id)
        .map_err(err_str)?;
    state.restart_proxy_if_running().await.map_err(err_str)?;
    Ok(cfg)
}

async fn fetch_model_ids(state: &Engine, profile_id: &str) -> Result<Vec<String>, String> {
    let cfg = state.config();
    let profile = cfg
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| format!("profile not found: {profile_id}"))?;
    let key = state
        .secrets()
        .get(&profile.id)
        .map_err(err_str)?
        .unwrap_or_default();
    let url = endpoint(&profile.base_url, "/v1/models");
    let mut req = default_upstream_client().get(&url);
    if !key.is_empty() {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let resp = req.send().await.map_err(err_str)?;
    if !resp.status().is_success() {
        return Err(format!("upstream returned {}", resp.status()));
    }
    let body: serde_json::Value = resp.json().await.map_err(err_str)?;
    let ids = body
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|v| v.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default();
    Ok(ids)
}

#[tauri::command]
pub async fn fetch_models(
    state: EngineState<'_>,
    profile_id: String,
) -> Result<Vec<String>, String> {
    fetch_model_ids(&state, &profile_id).await
}

#[tauri::command]
pub async fn test_provider(state: EngineState<'_>, profile_id: String) -> Result<String, String> {
    let ids = fetch_model_ids(&state, &profile_id).await?;
    Ok(format!("connected: {} models", ids.len()))
}

/// Verify a model ID by sending a minimal request to the provider.
/// Returns a short success line, or a redacted upstream error.
#[tauri::command]
pub async fn verify_model(
    state: EngineState<'_>,
    profile_id: String,
    model: String,
) -> Result<String, String> {
    state
        .verify_model(&profile_id, &model)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn toggle(state: EngineState<'_>, power: bool) -> Result<Status, String> {
    if power {
        state.toggle_on().await.map_err(err_str)
    } else {
        state.toggle_off().await.map_err(err_str)
    }
}

#[tauri::command]
pub fn get_status(state: EngineState<'_>) -> Result<Status, String> {
    Ok(state.status())
}

fn spawn_detached(program: &str, args: &[&str]) -> Result<(), String> {
    std::process::Command::new(program)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Best-effort close of the packaged Claude Desktop app whose executable lives
/// under `C:\Program Files\WindowsApps\claude_*`.
///
/// Only processes under the MSIX package directory are killed. `taskkill /IM`
/// is not safe here: `Claude.exe` also matches the CLI at
/// `%USERPROFILE%\.local\bin\claude.exe`.
fn close_packaged_claude() {
    let output = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_Process -Filter \"Name='Claude.exe'\" | \
             Where-Object { $_.ExecutablePath -and $_.ExecutablePath.ToLower().Contains('\\windowsapps\\claude_') } | \
             ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let _ = output;
}

const CLAUDE_AUMID: &str = "Claude_pzs8sxrjxfjjc!Claude";

/// Launch an MSIX app by its exact AUMID. `explorer.exe shell:AppsFolder\<aumid>`
/// is the supported shell path; a bare name like `Claude` silently falls back
/// to opening a Documents window.
fn launch_aumid(aumid: &str, manual: &str) -> Result<(), String> {
    let target = format!("shell:AppsFolder\\{aumid}");
    std::process::Command::new("explorer.exe")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|_| manual.to_string())
}

#[tauri::command]
pub fn restart_client() -> Result<(), String> {
    close_packaged_claude();
    std::thread::sleep(std::time::Duration::from_millis(700));
    launch_aumid(CLAUDE_AUMID, "Restart Claude Desktop manually")
}

#[tauri::command]
pub fn get_recovery_error(state: EngineState<'_>) -> Option<String> {
    state.take_recovery_error()
}

#[tauri::command]
pub fn open_logs(state: EngineState<'_>) -> Result<(), String> {
    let dir = state.logs_dir().to_path_buf();
    std::fs::create_dir_all(&dir).map_err(err_str)?;
    let dir_str = dir.to_string_lossy().to_string();
    spawn_detached("explorer.exe", &[dir_str.as_str()])
}

#[tauri::command]
pub fn set_theme(state: EngineState<'_>, theme: Theme) -> Result<AppConfig, String> {
    state
        .update_config(|cfg| cfg.theme = theme)
        .map_err(err_str)
}

#[tauri::command]
pub fn set_density(state: EngineState<'_>, density: Density) -> Result<AppConfig, String> {
    state
        .update_config(|cfg| cfg.density = density)
        .map_err(err_str)
}

#[tauri::command]
pub fn set_accent(state: EngineState<'_>, accent: Accent) -> Result<AppConfig, String> {
    state
        .update_config(|cfg| cfg.accent = accent)
        .map_err(err_str)
}

#[tauri::command]
pub fn set_tray_close_to_tray(
    state: EngineState<'_>,
    enabled: bool,
) -> Result<AppConfig, String> {
    state
        .update_config(|cfg| cfg.close_to_tray = enabled)
        .map_err(err_str)
}

#[tauri::command]
pub fn set_autostart(
    app: tauri::AppHandle,
    state: EngineState<'_>,
    enabled: bool,
) -> Result<AppConfig, String> {
    use tauri_plugin_autostart::ManagerExt;
    if enabled {
        app.autolaunch().enable().map_err(err_str)?;
    } else {
        app.autolaunch().disable().map_err(err_str)?;
    }
    // Verify the OS registration actually took effect before persisting the flag.
    let actual = app.autolaunch().is_enabled().map_err(err_str)?;
    if actual != enabled {
        return Err(
            "Windows startup registration did not change. Try running the installed app, not a portable copy."
                .to_string(),
        );
    }
    state
        .update_config(|cfg| cfg.autostart = enabled)
        .map_err(err_str)
}

#[tauri::command]
pub fn get_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub fn complete_onboarding(
    state: EngineState<'_>,
    remember: bool,
) -> Result<AppConfig, String> {
    state.complete_onboarding(remember).map_err(err_str)
}

#[tauri::command]
pub fn set_selected_model(state: EngineState<'_>, model: String) -> Result<AppConfig, String> {
    state.set_selected_model(model).map_err(err_str)
}

#[tauri::command]
pub fn set_proxy_token(state: EngineState<'_>, token: String) -> Result<AppConfig, String> {
    state.set_proxy_token(token).map_err(err_str)
}

#[tauri::command]
pub fn has_key(state: EngineState<'_>, profile_id: String) -> Result<bool, String> {
    state.has_key(&profile_id).map_err(err_str)
}

#[tauri::command]
pub fn get_app_models(state: EngineState<'_>) -> Vec<AppModel> {
    state.get_app_models()
}

//! Application engine: owns config, secrets, the running proxy, and client
//! config writers. All state transitions are transactional.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::Manager;

use crate::clients::claude_desktop::ClaudeDesktopWriter;
use crate::clients::{
    default_claude_root, recover_on_startup, ChangeRecord, ClientConfig, ConnectCtx,
    CLIENT_CLAUDE_DESKTOP,
};
use crate::config::{config_dir, load_config, save_config_at, AppConfig};
use crate::error::AppError;
use crate::journal::{clear_journal, remove_journal_record};
use crate::models::{claude_models, find_claude_model, AppModel};
use crate::proxy::server::{
    default_upstream_client, start_proxy, ProxyConfig, ProxyHandle, ProxyMetrics,
};
use crate::secrets::SecretStore;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub running: bool,
    pub port: u16,
    /// Stable local proxy token shown in the UI for manual app setup.
    pub token: String,
    pub requests: u64,
    pub errors: u64,
    pub clients: ClientStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClientStatus {
    pub claude: bool,
}

pub struct Running {
    pub handle: ProxyHandle,
    pub token: String,
    pub records: Vec<ChangeRecord>,
    pub metrics: Arc<ProxyMetrics>,
    /// Profile and key currently served by the proxy, kept so a failed
    /// restart can fall back to the previous upstream config.
    pub profile: crate::config::Profile,
    pub provider_key: String,
}

pub struct Engine {
    cfg: Mutex<AppConfig>,
    running: Mutex<Option<Running>>,
    /// Serializes toggle_on / toggle_off critical sections.
    op: tokio::sync::Mutex<()>,
    secrets: SecretStore,
    journal_dir: PathBuf,
    config_dir: PathBuf,
    claude_root: PathBuf,
    logs_dir: PathBuf,
    recovery_error: Mutex<Option<String>>,
    app_handle: Mutex<Option<tauri::AppHandle>>,
}

impl Engine {
    pub fn new(
        cfg: AppConfig,
        secrets: SecretStore,
        journal_dir: PathBuf,
        config_dir: PathBuf,
        claude_root: PathBuf,
    ) -> Self {
        let logs_dir = config_dir.join("logs");
        Engine {
            cfg: Mutex::new(cfg),
            running: Mutex::new(None),
            op: tokio::sync::Mutex::new(()),
            secrets,
            journal_dir,
            config_dir,
            claude_root,
            logs_dir,
            recovery_error: Mutex::new(None),
            app_handle: Mutex::new(None),
        }
    }

    /// Attach the Tauri app handle so the engine can emit status events.
    pub fn attach_app(&self, handle: tauri::AppHandle) {
        if let Ok(mut guard) = self.app_handle.lock() {
            *guard = Some(handle);
        }
    }

    /// Take the startup recovery error once, for the UI to display.
    pub fn take_recovery_error(&self) -> Option<String> {
        self.recovery_error
            .lock()
            .ok()
            .and_then(|mut g| g.take())
    }

    fn set_recovery_error(&self, msg: String) {
        if let Ok(mut guard) = self.recovery_error.lock() {
            *guard = Some(msg);
        }
    }

    pub fn new_real() -> Result<Self, AppError> {
        let cdir = config_dir();
        let mut cfg = load_config()?;
        // Migrate a stale selected model (e.g. an old catalog entry) to a
        // valid model.
        let before = cfg.selected_model.clone();
        ensure_valid_model(&mut cfg);
        if cfg.selected_model != before {
            save_config_at(&cdir, &cfg)?;
        }
        let journal_dir = cdir.join("journal");
        std::fs::create_dir_all(&journal_dir)?;
        Ok(Engine::new(
            cfg,
            SecretStore::new(),
            journal_dir,
            cdir,
            default_claude_root(),
        ))
    }

    pub fn config(&self) -> AppConfig {
        self.cfg
            .lock()
            .map(|c| c.clone())
            .unwrap_or_else(|_| AppConfig::default_for_dir(&self.config_dir))
    }

    pub fn status(&self) -> Status {
        let guard = self.running.lock();
        match guard.as_ref().ok().and_then(|r| r.as_ref()) {
            Some(running) => Status {
                running: true,
                port: running.handle.addr.port(),
                token: running.token.clone(),
                requests: running.metrics.requests.load(Ordering::Relaxed),
                errors: running.metrics.errors.load(Ordering::Relaxed),
                clients: ClientStatus {
                    claude: running
                        .records
                        .iter()
                        .any(|rec| rec.client == CLIENT_CLAUDE_DESKTOP),
                },
            },
            None => {
                let cfg = self.config();
                Status {
                    running: false,
                    port: cfg.port,
                    token: cfg.proxy_token.clone(),
                    requests: 0,
                    errors: 0,
                    clients: ClientStatus { claude: false },
                }
            }
        }
    }

    pub fn secrets(&self) -> &SecretStore {
        &self.secrets
    }

    /// Mutate and persist config atomically. Returns the new config.
    pub fn update_config(
        &self,
        map: impl FnOnce(&mut AppConfig),
    ) -> Result<AppConfig, AppError> {
        let mut guard = self
            .cfg
            .lock()
            .map_err(|_| AppError::Config("config lock poisoned".into()))?;
        map(&mut guard);
        save_config_at(&self.config_dir, &guard)?;
        Ok(guard.clone())
    }

    pub fn logs_dir(&self) -> &Path {
        &self.logs_dir
    }

    /// Persist the first-run onboarding choice: remember flag and the matching
    /// connect flag.
    pub fn complete_onboarding(&self, remember: bool) -> Result<AppConfig, AppError> {
        self.update_config(|cfg| {
            // `remember` controls whether the next launch skips onboarding.
            // The current session shows the shell via frontend state.
            cfg.onboarded = remember;
            cfg.connect_claude = true;
            cfg.selected_model = "claude-opus-5-6".into();
            ensure_valid_model(cfg);
        })
    }

    /// Change the model advertised to Claude Desktop. Takes effect on the
    /// next proxy start (OFF/ON), like profile edits.
    pub fn set_selected_model(&self, model: String) -> Result<AppConfig, AppError> {
        let model = model.trim().to_string();
        if model.is_empty() {
            return Err(AppError::Config("selected model must not be empty".into()));
        }
        self.update_config(|cfg| cfg.selected_model = model)
    }

    /// Replace the local proxy token. Refused while running to avoid mismatch
    /// with the token already written into client configs.
    pub fn set_proxy_token(&self, token: String) -> Result<AppConfig, AppError> {
        let token = token.trim().to_string();
        if token.len() < 8 {
            return Err(AppError::Config(
                "Proxy token must be at least 8 characters".into(),
            ));
        }
        if self.status().running {
            return Err(AppError::Config(
                "Turn the proxy OFF before changing the token".into(),
            ));
        }
        self.update_config(|cfg| cfg.proxy_token = token)
    }

    /// Whether a non-empty API key is stored for the profile.
    pub fn has_key(&self, profile_id: &str) -> Result<bool, AppError> {
        Ok(self
            .secrets
            .get(profile_id)?
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false))
    }

    /// Model catalog for the Claude model picker.
    pub fn get_app_models(&self) -> Vec<AppModel> {
        claude_models()
    }

    /// Verify a model ID by sending a minimal request to the profile's provider.
    /// Returns a short success line or a redacted upstream error.
    pub async fn verify_model(&self, profile_id: &str, model: &str) -> Result<String, AppError> {
        let model = model.trim();
        if model.is_empty() {
            return Err(AppError::Config("Enter a model ID first".into()));
        }
        let cfg = self.config();
        let profile = cfg
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .ok_or_else(|| AppError::Config(format!("profile not found: {profile_id}")))?;
        let key = self
            .secrets
            .get(&profile.id)?
            .unwrap_or_default();
        let (path, body) = match profile.dialect {
            crate::config::UpstreamDialect::Anthropic => (
                "/v1/messages",
                serde_json::json!({
                    "model": model,
                    "max_tokens": 1,
                    "messages": [{"role": "user", "content": "ping"}]
                }),
            ),
            crate::config::UpstreamDialect::OpenAiChat => (
                "/v1/chat/completions",
                serde_json::json!({
                    "model": model,
                    "max_tokens": 1,
                    "messages": [{"role": "user", "content": "ping"}]
                }),
            ),
        };
        let url = crate::proxy::models::endpoint(&profile.base_url, path);
        let mut req = default_upstream_client().post(&url).json(&body);
        if !key.is_empty() {
            req = req.header("Authorization", format!("Bearer {key}"));
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::Upstream(crate::proxy::redact(&format!("request failed: {e}"))))?;
        let status = resp.status();
        if status.is_success() {
            return Ok(format!("Model verified: {model}"));
        }
        let text = resp.text().await.unwrap_or_default();
        let short: String = text.chars().take(240).collect();
        Err(AppError::Upstream(crate::proxy::redact(&format!(
            "Provider returned {} for {model}: {}",
            status.as_u16(),
            short.trim()
        ))))
    }

    /// Restore any config files left behind by a previous crash.
    /// On failure the error is logged and kept for the UI banner.
    pub fn recover(&self) -> Result<(), AppError> {
        let res = recover_on_startup(&self.journal_dir, &self.claude_root);
        if let Err(err) = &res {
            eprintln!("recovery failed: {err}");
            self.set_recovery_error(err.to_string());
        }
        res
    }

    pub async fn toggle_on(&self) -> Result<Status, AppError> {
        let _op = self.op.lock().await;
        if self.status().running {
            return Ok(self.status());
        }

        // Snapshot everything we need from config without holding the lock.
        let cfg = self.config();
        let profile = cfg
            .profiles
            .iter()
            .find(|p| p.id == cfg.active_profile)
            .or_else(|| cfg.profiles.first())
            .cloned()
            .ok_or_else(|| AppError::Config("no active profile configured".into()))?;
        let key = self
            .secrets
            .get(&profile.id)?
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| AppError::Config("API key missing for profile".into()))?;

        // Stable token: generate once, persist, reuse across toggles. Claude
        // Desktop seals the key into configLibrary, so a rotating token would
        // force a re-paste after every restart.
        let token = if cfg.proxy_token.trim().is_empty() {
            let fresh = generate_token();
            let mut guard = self
                .cfg
                .lock()
                .map_err(|_| AppError::Config("config lock poisoned".into()))?;
            guard.proxy_token = fresh.clone();
            save_config_at(&self.config_dir, &guard)?;
            fresh
        } else {
            cfg.proxy_token.clone()
        };
        let metrics = Arc::new(ProxyMetrics::default());
        let proxy_cfg = ProxyConfig {
            port: cfg.port,
            token: token.clone(),
            profile: profile.clone(),
            provider_key: key.clone(),
            upstream: default_upstream_client(),
            metrics: metrics.clone(),
            log_path: Some(self.logs_dir.join("proxy.log")),
            selected_claude_model: find_claude_model(&cfg.selected_model),
        };
        let handle = match start_proxy(proxy_cfg.clone()).await {
            Ok(h) => h,
            Err(_) => {
                // Configured port occupied: retry once on an OS-picked free port.
                let mut retry = proxy_cfg;
                retry.port = 0;
                start_proxy(retry).await?
            }
        };
        let actual_port = handle.addr.port();

        let ctx = ConnectCtx {
            port: actual_port,
            token: token.clone(),
            mapping: profile.models.clone(),
            base_url_for_model: profile.base_url.clone(),
            journal_dir: Some(self.journal_dir.clone()),
        };

        let rec = match self.apply_client(&ctx) {
            Ok(rec) => rec,
            Err(err) => {
                let h = handle;
                let _ = h.shutdown.send(());
                let _ = tokio::time::timeout(Duration::from_secs(5), h.join).await;
                return Err(err);
            }
        };
        let records: Vec<ChangeRecord> = vec![rec];

        // Persist connection flag BEFORE committing `running`. On failure, roll
        // back the applied client config and stop the proxy.
        let save_res: Result<(), AppError> = (|| {
            let mut guard = self
                .cfg
                .lock()
                .map_err(|_| AppError::Config("config lock poisoned".into()))?;
            let mut next = guard.clone();
            next.connect_claude = true;
            save_config_at(&self.config_dir, &next)?;
            *guard = next;
            Ok(())
        })();
        if let Err(err) = save_res {
            self.rollback_applied(&records);
            let _ = handle.shutdown.send(());
            let _ = tokio::time::timeout(Duration::from_secs(5), handle.join).await;
            return Err(err);
        }

        let running = Running {
            handle,
            token,
            records,
            metrics: metrics.clone(),
            profile,
            provider_key: key,
        };
        if let Ok(mut guard) = self.running.lock() {
            *guard = Some(running);
        }
        self.spawn_status_watcher(metrics);

        Ok(self.status())
    }

    /// Spawn a lightweight task that emits `status-changed` when metrics change
    /// (debounced) and exits when the proxy shuts down. No-op without a Tauri handle.
    fn spawn_status_watcher(&self, metrics: Arc<ProxyMetrics>) {
        let handle = match self.app_handle.lock() {
            Ok(g) => g.clone(),
            Err(_) => None,
        };
        let Some(handle) = handle else {
            return;
        };
        tauri::async_runtime::spawn(async move {
            use tauri::Emitter;
            loop {
                tokio::select! {
                    _ = metrics.changed.notified() => {
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        let _ = handle.emit("status-changed", ());
                    }
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {
                        // Exit once this metrics arc no longer belongs to the
                        // active proxy (toggle_off or a fresh toggle_on).
                        if let Some(shield) = handle.try_state::<Arc<Engine>>() {
                            let current = shield
                                .running
                                .lock()
                                .ok()
                                .and_then(|g| g.as_ref().map(|r| r.metrics.clone()));
                            if !current
                                .map(|m| Arc::ptr_eq(&m, &metrics))
                                .unwrap_or(false)
                            {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                }
            }
        });
    }

    /// Restart the running proxy with the current active profile and key so
    /// profile edits take effect immediately. Client config files are left
    /// untouched: they point at the same stable port and token, and the
    /// journal records are preserved. No-op when the proxy is stopped.
    pub async fn restart_proxy_if_running(&self) -> Result<Status, AppError> {
        let _op = self.op.lock().await;
        let previous = {
            let guard = self
                .running
                .lock()
                .map_err(|_| AppError::Config("engine lock poisoned".into()))?;
            match guard.as_ref() {
                Some(r) => Some((
                    r.handle.addr.port(),
                    r.token.clone(),
                    r.records.clone(),
                    r.profile.clone(),
                    r.provider_key.clone(),
                )),
                None => None,
            }
        };
        let Some((port, token, records, old_profile, old_key)) = previous else {
            return Ok(self.status());
        };

        let cfg = self.config();
        let next_profile = cfg
            .profiles
            .iter()
            .find(|p| p.id == cfg.active_profile)
            .or_else(|| cfg.profiles.first())
            .cloned();
        let next_key = match next_profile.as_ref() {
            Some(p) => self
                .secrets
                .get(&p.id)?
                .filter(|k| !k.trim().is_empty()),
            None => None,
        };
        let (Some(next_profile), Some(next_key)) = (next_profile, next_key) else {
            // No usable profile/key: keep the running proxy on its old config.
            return Ok(self.status());
        };
        if next_profile == old_profile && next_key == old_key {
            return Ok(self.status());
        }

        // Stop the old listener without restoring client configs.
        let old_handle = {
            let mut guard = self
                .running
                .lock()
                .map_err(|_| AppError::Config("engine lock poisoned".into()))?;
            guard.take().map(|r| r.handle)
        };
        if let Some(handle) = old_handle {
            let _ = handle.shutdown.send(());
            let _ = tokio::time::timeout(Duration::from_secs(5), handle.join).await;
        }

        let selected_claude_model = find_claude_model(&cfg.selected_model);
        let start = |profile: crate::config::Profile, provider_key: String| {
            let metrics = Arc::new(ProxyMetrics::default());
            let proxy_cfg = ProxyConfig {
                port,
                token: token.clone(),
                profile,
                provider_key,
                upstream: default_upstream_client(),
                metrics: metrics.clone(),
                log_path: Some(self.logs_dir.join("proxy.log")),
                selected_claude_model: selected_claude_model.clone(),
            };
            async move {
                let handle = start_proxy(proxy_cfg).await?;
                Ok::<_, AppError>((handle, metrics))
            }
        };

        match start(next_profile.clone(), next_key.clone()).await {
            Ok((handle, metrics)) => {
                let running = Running {
                    handle,
                    token,
                    records,
                    metrics: metrics.clone(),
                    profile: next_profile,
                    provider_key: next_key,
                };
                if let Ok(mut guard) = self.running.lock() {
                    *guard = Some(running);
                }
                self.spawn_status_watcher(metrics);
                Ok(self.status())
            }
            Err(err) => {
                // Fall back to the previous profile/key on the same port.
                match start(old_profile.clone(), old_key.clone()).await {
                    Ok((handle, metrics)) => {
                        let running = Running {
                            handle,
                            token,
                            records,
                            metrics: metrics.clone(),
                            profile: old_profile,
                            provider_key: old_key,
                        };
                        if let Ok(mut guard) = self.running.lock() {
                            *guard = Some(running);
                        }
                        self.spawn_status_watcher(metrics);
                        // New profile failed to start: old one is back, report error.
                        Err(err)
                    }
                    Err(_) => Err(err),
                }
            }
        }
    }

    pub async fn toggle_off(&self) -> Result<Status, AppError> {
        let _op = self.op.lock().await;
        let running = {
            let mut guard = self
                .running
                .lock()
                .map_err(|_| AppError::Config("engine lock poisoned".into()))?;
            guard.take()
        };
        let Some(running) = running else {
            return Ok(self.status());
        };

        let _ = running.handle.shutdown.send(());
        let _ = tokio::time::timeout(Duration::from_secs(5), running.handle.join).await;

        let mut first_err: Option<AppError> = None;
        let mut all_restored = true;
        for rec in running.records.iter().rev() {
            match self.restore_record(rec) {
                Ok(()) => {
                    let _ = remove_journal_record(&self.journal_dir, rec);
                }
                Err(err) => {
                    all_restored = false;
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }
        if all_restored {
            let _ = clear_journal(&self.journal_dir);
        }
        match first_err {
            Some(err) => Err(err),
            None => Ok(self.status()),
        }
    }

    /// Restore applied records in reverse order, removing journal entries only
    /// for records whose restore succeeded.
    fn rollback_applied(&self, records: &[ChangeRecord]) {
        let mut all_restored = true;
        for rec in records.iter().rev() {
            if self.restore_record(rec).is_ok() {
                let _ = remove_journal_record(&self.journal_dir, rec);
            } else {
                all_restored = false;
            }
        }
        if all_restored {
            let _ = clear_journal(&self.journal_dir);
        }
    }

    fn apply_client(&self, ctx: &ConnectCtx) -> Result<ChangeRecord, AppError> {
        ClaudeDesktopWriter::at(&self.claude_root).apply(ctx)
    }

    fn restore_record(&self, rec: &ChangeRecord) -> Result<(), AppError> {
        match rec.client.as_str() {
            CLIENT_CLAUDE_DESKTOP => {
                ClaudeDesktopWriter::at(&self.claude_root).restore(rec)
            }
            other => Err(AppError::Config(format!("unknown client: {other}"))),
        }
    }
}

fn generate_token() -> String {
    crate::config::generate_token()
}

/// Ensure `selected_model` belongs to the Claude catalog. Keeps a valid
/// existing choice; otherwise picks the default model.
fn ensure_valid_model(cfg: &mut AppConfig) {
    let catalog = claude_models();
    if catalog.iter().any(|m| m.id == cfg.selected_model) {
        return;
    }
    let preferred = "claude-opus-5-6";
    if let Some(found) = catalog.iter().find(|m| m.id == preferred) {
        cfg.selected_model = found.id.clone();
    } else if let Some(first) = catalog.first() {
        cfg.selected_model = first.id.clone();
    }
}

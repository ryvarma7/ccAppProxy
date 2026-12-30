#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::routing::{get, post};
use axum::{Json, Router};
use ccappproxy_lib::config::{AppConfig, Profile, UpstreamDialect};
use ccappproxy_lib::engine::Engine;
use ccappproxy_lib::journal::load_journal;
use ccappproxy_lib::models::ModelMapping;
use ccappproxy_lib::secrets::SecretStore;
use serde_json::{json, Value};

async fn mock_upstream() -> String {
    let app = Router::new()
        .route(
            "/v1/messages",
            post(|Json(_body): Json<Value>| async move {
                Json(json!({
                    "id": "msg_1",
                    "type": "message",
                    "role": "assistant",
                    "model": "m",
                    "content": [{"type": "text", "text": "hi"}],
                    "stop_reason": "end_turn",
                    "usage": {"input_tokens": 1, "output_tokens": 1}
                }))
            }),
        )
        .route(
            "/v1/models",
            get(|| async { Json(json!({"data": [{"id": "m1"}]})) }),
        );
    let (base, _handle) = support::spawn_mock(app).await;
    base
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

fn test_cfg(port: u16, base_url: &str) -> AppConfig {
    let mut cfg = AppConfig::default_for_dir(Path::new("."));
    cfg.port = port;
    cfg.active_profile = "p1".into();
    cfg.profiles = vec![Profile {
        id: "p1".into(),
        name: "Mock".into(),
        base_url: base_url.into(),
        dialect: UpstreamDialect::Anthropic,
        models: ModelMapping {
            main: "target:cheapest".into(),
            background: None,
            subagent: None,
        },
    }];
    cfg
}

struct TestEnv {
    engine: Engine,
    _root: tempfile::TempDir,
    journal_dir: PathBuf,
    claude_path: PathBuf,
}

fn make_env(cfg: AppConfig, with_key: bool) -> TestEnv {
    let root = tempfile::tempdir().unwrap();
    let config_dir = root.path().join("config");
    let journal_dir = root.path().join("journal");
    let claude_root = root.path().join("claude");
    fs::create_dir_all(&claude_root).unwrap();
    let engine = Engine::new(
        cfg,
        SecretStore::new_in_memory(),
        journal_dir.clone(),
        config_dir.clone(),
        claude_root.clone(),
    );
    if with_key {
        engine.secrets().set("p1", "sk-test").unwrap();
    }
    let claude_path = claude_root.join("claude_desktop_config.json");
    TestEnv {
        engine,
        _root: root,
        journal_dir,
        claude_path,
    }
}

async fn http_get(url: &str, token: &str) -> Result<reqwest::Response, reqwest::Error> {
    tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .get(url)
            .header("Authorization", format!("Bearer {token}"))
            .send(),
    )
    .await
    .expect("request timed out")
}

#[tokio::test]
async fn toggle_on_writes_claude_config_and_proxy_answers() {
    let base = mock_upstream().await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);
    fs::write(&env.claude_path, br#"{"keep":true}"#).unwrap();

    let status = tokio::time::timeout(
        Duration::from_secs(5),
        env.engine.toggle_on(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(status.running);
    assert_eq!(status.port, port);
    assert!(status.clients.claude);

    let claude: Value =
        serde_json::from_str(&fs::read_to_string(&env.claude_path).unwrap()).unwrap();
    assert_eq!(claude["keep"], json!(true));
    assert_eq!(claude["inferenceProvider"], json!("gateway"));
    assert_eq!(
        claude["inferenceGatewayBaseUrl"],
        json!(format!("http://127.0.0.1:{port}/claude-desktop"))
    );
    assert_eq!(claude["inferenceGatewayAuthScheme"], json!("bearer"));
    let token = claude["inferenceGatewayApiKey"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 32);
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()));

    // Proxy answers /claude-desktop/v1/messages using the token from Claude config.
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{port}/claude-desktop/v1/messages"
            ))
            .header("Authorization", format!("Bearer {token}"))
            .json(&json!({
                "model": "claude-sonnet-4-5",
                "messages": [{"role": "user", "content": "hello"}]
            }))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["content"][0]["text"], "hi");
    assert_eq!(env.engine.status().requests, 1);

    // Claude Desktop model catalog answers with same token.
    let resp = http_get(
        &format!("http://127.0.0.1:{port}/claude-desktop/v1/models"),
        &token,
    )
    .await
    .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(env.engine.status().requests, 2);

    env.engine.toggle_off().await.unwrap();
}

#[tokio::test]
async fn toggle_off_restores_configs_and_stops_listener() {
    let base = mock_upstream().await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);
    let claude_orig: &[u8] = br#"{"keep":true}"#;
    fs::write(&env.claude_path, claude_orig).unwrap();

    env.engine.toggle_on().await.unwrap();
    let status = env.engine.toggle_off().await.unwrap();
    assert!(!status.running);
    assert!(!status.clients.claude);
    assert_eq!(fs::read(&env.claude_path).unwrap(), claude_orig);
    assert!(load_journal(&env.journal_dir).unwrap().is_empty());

    // Listener refuses connections now.
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}/health"))
            .send(),
    )
    .await;
    match result {
        Ok(Err(_)) => {}
        other => panic!("expected connection error after toggle_off, got {other:?}"),
    }
}

#[tokio::test]
async fn toggle_on_invalid_claude_config_fails_cleanly() {
    let base = mock_upstream().await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);
    let claude_orig: &[u8] = b"{not json";
    fs::write(&env.claude_path, claude_orig).unwrap();

    let err = env.engine.toggle_on().await.unwrap_err();
    assert!(!err.to_string().is_empty(), "unexpected error: {err}");
    assert_eq!(fs::read(&env.claude_path).unwrap(), claude_orig);
    assert!(load_journal(&env.journal_dir).unwrap().is_empty());
    assert!(!env.engine.status().running);

    let result = tokio::time::timeout(
        Duration::from_secs(10),
        reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}/health"))
            .send(),
    )
    .await;
    match result {
        Ok(Err(_)) => {}
        other => panic!("expected proxy stopped after failed toggle_on, got {other:?}"),
    }
}

#[tokio::test]
async fn toggle_on_requires_api_key() {
    let base = mock_upstream().await;
    let env = make_env(test_cfg(free_port(), &base), false);
    let claude_orig: &[u8] = br#"{"keep":true}"#;
    fs::write(&env.claude_path, claude_orig).unwrap();

    let err = env.engine.toggle_on().await.unwrap_err();
    assert!(err.to_string().contains("API key missing"), "got: {err}");
    assert_eq!(fs::read(&env.claude_path).unwrap(), claude_orig);
    assert!(!env.engine.status().running);
}

#[tokio::test]
async fn token_is_stable_across_toggles() {
    let base = mock_upstream().await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);

    env.engine.toggle_on().await.unwrap();
    let t1: Value =
        serde_json::from_str(&fs::read_to_string(&env.claude_path).unwrap()).unwrap();
    let t1 = t1["inferenceGatewayApiKey"].as_str().unwrap().to_string();
    env.engine.toggle_off().await.unwrap();

    env.engine.toggle_on().await.unwrap();
    let t2: Value =
        serde_json::from_str(&fs::read_to_string(&env.claude_path).unwrap()).unwrap();
    let t2 = t2["inferenceGatewayApiKey"].as_str().unwrap().to_string();
    env.engine.toggle_off().await.unwrap();

    assert_eq!(t1.len(), 32);
    assert_eq!(t2.len(), 32);
    // Stable token: Claude Desktop seals the key, so it must survive toggles.
    assert_eq!(t1, t2);
    assert_eq!(env.engine.status().token, t1);
}

#[tokio::test]
async fn port_in_use_falls_back_to_free_port() {
    let base = mock_upstream().await;
    let occupied = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let busy_port = occupied.local_addr().unwrap().port();
    let env = make_env(test_cfg(busy_port, &base), true);

    let status = env.engine.toggle_on().await.unwrap();
    assert!(status.running);
    assert_ne!(status.port, busy_port);

    let claude: Value =
        serde_json::from_str(&fs::read_to_string(&env.claude_path).unwrap()).unwrap();
    assert_eq!(
        claude["inferenceGatewayBaseUrl"],
        json!(format!(
            "http://127.0.0.1:{}/claude-desktop",
            status.port
        ))
    );
    let token = claude["inferenceGatewayApiKey"].as_str().unwrap();
    let resp = http_get(
        &format!("http://127.0.0.1:{}/claude-desktop/v1/models", status.port),
        token,
    )
    .await
    .unwrap();
    assert_eq!(resp.status(), 200);

    drop(occupied);
    env.engine.toggle_off().await.unwrap();
}

#[tokio::test]
async fn toggle_off_restore_failure_keeps_record_for_recovery() {
    let base = mock_upstream().await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);
    fs::write(&env.claude_path, br#"{"keep":true}"#).unwrap();

    env.engine.toggle_on().await.unwrap();
    // Break the Claude backup so restore fails.
    let backup = env
        .claude_path
        .parent()
        .unwrap()
        .join("ccappproxy-backups")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let backup_bytes = fs::read(&backup).unwrap();
    fs::remove_file(&backup).unwrap();

    let err = env.engine.toggle_off().await.unwrap_err();
    assert!(!err.to_string().is_empty());
    // Record must remain in the journal so startup recovery can retry it.
    assert!(!env.engine.status().running);
    assert_eq!(load_journal(&env.journal_dir).unwrap().len(), 1);

    // Restore the backup; recovery now succeeds and restores bytes.
    fs::write(&backup, &backup_bytes).unwrap();
    env.engine.recover().unwrap();
    assert_eq!(fs::read(&env.claude_path).unwrap(), br#"{"keep":true}"#);
    assert!(load_journal(&env.journal_dir).unwrap().is_empty());
}

#[tokio::test]
async fn concurrent_toggle_on_starts_single_proxy() {
    let base = mock_upstream().await;
    let env = make_env(test_cfg(free_port(), &base), true);

    let (r1, r2) = tokio::join!(
        env.engine.toggle_on(),
        env.engine.toggle_on()
    );
    assert!(r1.is_ok());
    assert!(r2.is_ok());
    let status = env.engine.status();
    assert!(status.running);
    assert!(status.clients.claude);
    // Client applied exactly once.
    let journal = load_journal(&env.journal_dir).unwrap();
    assert_eq!(journal.len(), 1);

    env.engine.toggle_off().await.unwrap();
}

#[tokio::test]
async fn toggle_on_save_config_failure_rolls_back() {
    let base = mock_upstream().await;
    let port = free_port();
    let root = tempfile::tempdir().unwrap();
    // Make config_dir a regular file so save_config_at fails.
    let config_dir = root.path().join("config-is-a-file");
    fs::write(&config_dir, b"not a dir").unwrap();
    let journal_dir = root.path().join("journal");
    let claude_root = root.path().join("claude");
    fs::create_dir_all(&claude_root).unwrap();
    let engine = Engine::new(
        test_cfg(port, &base),
        SecretStore::new_in_memory(),
        journal_dir.clone(),
        config_dir,
        claude_root.clone(),
    );
    engine.secrets().set("p1", "sk-test").unwrap();
    let claude_path = claude_root.join("claude_desktop_config.json");
    let claude_orig: &[u8] = br#"{"keep":true}"#;
    fs::write(&claude_path, claude_orig).unwrap();

    let err = engine.toggle_on().await.unwrap_err();
    assert!(!err.to_string().is_empty());
    assert_eq!(fs::read(&claude_path).unwrap(), claude_orig);
    assert!(load_journal(&journal_dir).unwrap().is_empty());
    assert!(!engine.status().running);

    let result = tokio::time::timeout(
        Duration::from_secs(10),
        reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}/health"))
            .send(),
    )
    .await;
    match result {
        Ok(Err(_)) => {}
        other => panic!("expected proxy stopped after save failure, got {other:?}"),
    }
}

#[tokio::test]
async fn recover_failure_is_surfaced_once_via_take_recovery_error() {
    let base = mock_upstream().await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        test_cfg(free_port(), &base),
        SecretStore::new_in_memory(),
        root.path().join("journal"),
        root.path().join("config"),
        root.path().join("claude"),
    );
    // Corrupt journal so recovery fails.
    let journal_dir = root.path().join("journal");
    fs::create_dir_all(&journal_dir).unwrap();
    fs::write(journal_dir.join("journal.json"), "{not json").unwrap();
    assert!(engine.recover().is_err());
    assert!(engine.take_recovery_error().is_some());
    assert!(engine.take_recovery_error().is_none());
}

#[tokio::test]
async fn request_log_file_written_while_running() {
    let base = mock_upstream().await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);
    env.engine.toggle_on().await.unwrap();
    let token = {
        let claude: Value =
            serde_json::from_str(&fs::read_to_string(&env.claude_path).unwrap()).unwrap();
        claude["inferenceGatewayApiKey"].as_str().unwrap().to_string()
    };
    let resp = http_get(&format!("http://127.0.0.1:{port}/claude-desktop/v1/models"), &token)
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let log = env._root.path().join("config").join("logs").join("proxy.log");
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("/v1/models"), "{text}");
    assert!(text.contains("status=200"), "{text}");
    env.engine.toggle_off().await.unwrap();
}

#[tokio::test]
async fn complete_onboarding_sets_remember_and_connect_flag() {
    let base = mock_upstream().await;
    let env = make_env(test_cfg(free_port(), &base), true);

    let cfg = env.engine.complete_onboarding(true).unwrap();
    assert!(cfg.onboarded);
    assert!(cfg.connect_claude);

    let cfg = env.engine.complete_onboarding(false).unwrap();
    assert!(!cfg.onboarded);
    assert!(cfg.connect_claude);
}

#[tokio::test]
async fn set_selected_model_changes_claude_route() {
    let base = mock_upstream().await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);

    assert!(env.engine.set_selected_model("  ".into()).is_err());
    let cfg = env.engine.set_selected_model("claude-opus-5-6".into()).unwrap();
    assert_eq!(cfg.selected_model, "claude-opus-5-6");

    env.engine.toggle_on().await.unwrap();
    let token = env.engine.status().token;

    // Claude Desktop discovery advertises the selected model.
    let resp = http_get(
        &format!("http://127.0.0.1:{port}/claude-desktop/v1/models"),
        &token,
    )
    .await
    .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["data"][0]["id"], "claude-opus-5-6");
    assert_eq!(body["data"][0]["display_name"], "Opus 5.6");
    assert_eq!(body["data"][0]["anthropic_family_tier"], "opus");

    env.engine.toggle_off().await.unwrap();
}

#[tokio::test]
async fn set_proxy_token_validates_and_rejects_while_running() {
    let base = mock_upstream().await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);

    let err = env.engine.set_proxy_token("short".into()).unwrap_err();
    assert!(
        err.to_string().contains("Proxy token must be at least 8 characters"),
        "got: {err}"
    );
    assert!(env.engine.set_proxy_token("        ".into()).is_err());

    let cfg = env.engine.set_proxy_token("  my-token-1234  ".into()).unwrap();
    assert_eq!(cfg.proxy_token, "my-token-1234");
    assert_eq!(env.engine.status().token, "my-token-1234");

    env.engine.toggle_on().await.unwrap();
    let err = env.engine.set_proxy_token("another-token-5678".into()).unwrap_err();
    assert!(
        err.to_string().contains("Turn the proxy OFF before changing the token"),
        "got: {err}"
    );
    assert_eq!(env.engine.status().token, "my-token-1234");
    env.engine.toggle_off().await.unwrap();
}

#[tokio::test]
async fn has_key_reports_stored_non_empty_key() {
    let base = mock_upstream().await;
    let env = make_env(test_cfg(free_port(), &base), true);
    assert!(env.engine.has_key("p1").unwrap());
    assert!(!env.engine.has_key("missing").unwrap());
    env.engine.secrets().set("blank", "   ").unwrap();
    assert!(!env.engine.has_key("blank").unwrap());
    env.engine.secrets().delete("p1").unwrap();
    assert!(!env.engine.has_key("p1").unwrap());
}

#[tokio::test]
async fn restart_proxy_if_running_applies_new_profile_model() {
    use std::sync::{Arc, Mutex};

    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let capture = seen.clone();
    let app = Router::new().route(
        "/v1/messages",
        post(move |Json(body): Json<Value>| {
            let capture = capture.clone();
            async move {
                capture.lock().unwrap().push(body);
                Json(json!({
                    "id": "msg_1",
                    "type": "message",
                    "role": "assistant",
                    "model": "m",
                    "content": [{"type": "text", "text": "hi"}],
                    "stop_reason": "end_turn",
                    "usage": {"input_tokens": 1, "output_tokens": 1}
                }))
            }
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let port = free_port();
    let env = make_env(test_cfg(port, &base), true);
    fs::write(&env.claude_path, br#"{"keep":true}"#).unwrap();

    let status = env.engine.toggle_on().await.unwrap();
    let token = status.token.clone();
    let journal_before = load_journal(&env.journal_dir).unwrap().len();
    assert_eq!(journal_before, 1);
    let claude_while_running = fs::read(&env.claude_path).unwrap();

    // Change the active profile's main model, then restart the proxy.
    env.engine
        .update_config(|cfg| {
            cfg.profiles[0].models.main = "model-b:cheapest".into();
        })
        .unwrap();
    let status = env.engine.restart_proxy_if_running().await.unwrap();
    assert!(status.running);
    assert_eq!(status.port, port);
    assert_eq!(status.token, token);
    assert!(status.clients.claude);
    // Client config untouched, journal unchanged.
    assert_eq!(fs::read(&env.claude_path).unwrap(), claude_while_running);
    assert_eq!(load_journal(&env.journal_dir).unwrap().len(), journal_before);

    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{port}/claude-desktop/v1/messages"
            ))
            .header("Authorization", format!("Bearer {token}"))
            .json(&json!({
                "model": "claude-sonnet-4-5",
                "messages": [{"role": "user", "content": "hello"}]
            }))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 200);
    let bodies = seen.lock().unwrap();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["model"], "model-b:cheapest");

    env.engine.toggle_off().await.unwrap();
}

#[tokio::test]
async fn restart_proxy_if_running_is_noop_when_stopped() {
    let base = mock_upstream().await;
    let env = make_env(test_cfg(free_port(), &base), true);
    let status = env.engine.restart_proxy_if_running().await.unwrap();
    assert!(!status.running);
}

#[tokio::test]
async fn get_app_models_returns_claude_catalog() {
    let base = mock_upstream().await;
    let env = make_env(test_cfg(free_port(), &base), true);
    let models = env.engine.get_app_models();
    assert_eq!(models.len(), 4);
    assert_eq!(models[0].id, "claude-opus-5-6");
    let json = serde_json::to_value(&models).unwrap();
    assert_eq!(json[0]["label"], "Opus 5.6");
    assert_eq!(json[0]["tier"], "opus");
}

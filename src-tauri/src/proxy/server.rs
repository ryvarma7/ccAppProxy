//! HTTP server that exposes the local loopback proxy routes.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Value};
use tokio::sync::{oneshot, Notify};

use crate::config::{Profile, UpstreamDialect};
use crate::error::AppError;
use crate::models::{map_model, AppModel};
use crate::proxy::log as request_log;
use crate::proxy::models::{claude_desktop_models_list, endpoint, models_list};
use crate::proxy::passthrough;
use crate::proxy::translate_anthropic::{
    anthropic_to_chat_request, chat_chunk_to_anthropic_events, finish_anthropic_stream, StreamState,
};
use crate::proxy::{map_error_status, Dialect};

/// Request/error counters shared with the engine.
#[derive(Debug, Default)]
pub struct ProxyMetrics {
    pub requests: AtomicU64,
    pub errors: AtomicU64,
    /// Notified whenever `requests` or `errors` changes.
    pub changed: Notify,
}

impl ProxyMetrics {
    pub fn inc_requests(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_one();
    }

    pub fn inc_errors(&self) {
        self.errors.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_one();
    }
}

/// Everything the proxy server needs to handle requests.
#[derive(Clone)]
pub struct ProxyConfig {
    pub port: u16,
    pub token: String,
    pub profile: Profile,
    pub provider_key: String,
    pub upstream: reqwest::Client,
    pub metrics: Arc<ProxyMetrics>,
    /// When set, one metadata line per request is appended to this file.
    pub log_path: Option<PathBuf>,
    /// Claude model advertised by `/claude-desktop/v1/models`.
    pub selected_claude_model: AppModel,
}

/// Handle to a running proxy server. Dropping or sending on `shutdown` stops it.
pub struct ProxyHandle {
    pub addr: SocketAddr,
    pub shutdown: oneshot::Sender<()>,
    pub join: tokio::task::JoinHandle<()>,
}

/// Shared upstream client with connect 15 s and stream idle 300 s timeouts.
/// Reused across toggles and probes so the TLS/connection pool is not rebuilt
/// on every call.
pub fn default_upstream_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(Duration::from_secs(300))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

type SharedConfig = Arc<ProxyConfig>;

/// Build the proxy router. Exposed for tests; `start_proxy` serves it on loopback.
pub fn router(cfg: SharedConfig) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/messages", post(handle_messages))
        .route("/claude-desktop/v1/messages", post(handle_messages))
        .route("/v1/messages/count_tokens", post(handle_count_tokens))
        .route(
            "/claude-desktop/v1/messages/count_tokens",
            post(handle_count_tokens),
        )
        .route("/v1/models", get(handle_models))
        .route("/claude-desktop/v1/models", get(handle_claude_desktop_models))
        .fallback(handle_not_found)
        .with_state(cfg)
}

/// Bind loopback and serve until `shutdown` is signalled.
pub async fn start_proxy(cfg: ProxyConfig) -> Result<ProxyHandle, AppError> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", cfg.port))
        .await
        .map_err(|e| AppError::Proxy(format!("bind 127.0.0.1:{}: {e}", cfg.port)))?;
    let addr = listener
        .local_addr()
        .map_err(|e| AppError::Proxy(e.to_string()))?;
    let app = router(Arc::new(cfg));
    let (shutdown, rx) = oneshot::channel::<()>();
    let join = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    Ok(ProxyHandle {
        addr,
        shutdown,
        join,
    })
}

// ---------------------------------------------------------------------------
// Guard: Host + auth checks
// ---------------------------------------------------------------------------

/// Constant-time exact byte comparison for secrets.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn host_allowed(headers: &HeaderMap) -> bool {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| headers.get("authority").and_then(|v| v.to_str().ok()))
        .map(|s| s.trim());
    let Some(host) = host else {
        return false;
    };
    host.eq_ignore_ascii_case("localhost")
        || host.eq_ignore_ascii_case("127.0.0.1")
        || host
            .get(..10)
            .map(|p| p.eq_ignore_ascii_case("localhost:"))
            .unwrap_or(false)
        || host
            .get(..10)
            .map(|p| p.eq_ignore_ascii_case("127.0.0.1:"))
            .unwrap_or(false)
}

fn extract_bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, rest) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn extract_x_api_key(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn authorized(headers: &HeaderMap, expected: &str) -> bool {
    if let Some(t) = extract_bearer(headers) {
        if constant_time_eq(t.as_bytes(), expected.as_bytes()) {
            return true;
        }
    }
    if let Some(t) = extract_x_api_key(headers) {
        if constant_time_eq(t.as_bytes(), expected.as_bytes()) {
            return true;
        }
    }
    false
}

fn auth_error(_dialect: Dialect) -> Response {
    let body = json!({
        "type": "error",
        "error": {"type": "authentication_error", "message": "invalid proxy token"}
    });
    (StatusCode::UNAUTHORIZED, axum::Json(body)).into_response()
}

fn forbidden(dialect: Dialect) -> Response {
    let body = map_error_status(403, &json!({"error": {"message": "forbidden host"}}), dialect);
    (StatusCode::FORBIDDEN, axum::Json(body)).into_response()
}

fn json_error(status: StatusCode, dialect: Dialect, message: &str) -> Response {
    let body = map_error_status(status.as_u16(), &json!({"error": {"message": message}}), dialect);
    (status, axum::Json(body)).into_response()
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

async fn health() -> &'static str {
    "ok"
}

async fn handle_not_found(method: Method, uri: axum::http::Uri) -> Response {
    let _ = (method, uri);
    (
        StatusCode::NOT_FOUND,
        axum::Json(json!({
            "type": "error",
            "error": {"type": "not_found_error", "message": "not found"}
        })),
    )
        .into_response()
}

async fn handle_claude_desktop_models(State(cfg): State<SharedConfig>, headers: HeaderMap) -> Response {
    if !host_allowed(&headers) {
        return forbidden(Dialect::Anthropic);
    }
    if !authorized(&headers, &cfg.token) {
        return auth_error(Dialect::Anthropic);
    }
    cfg.metrics.inc_requests();
    log_request(&cfg, "GET", "/v1/models", "", "", StatusCode::OK, Instant::now(), Some(0));
    axum::Json(claude_desktop_models_list(&cfg.selected_claude_model)).into_response()
}

async fn handle_models(State(cfg): State<SharedConfig>, headers: HeaderMap) -> Response {
    if !host_allowed(&headers) {
        return forbidden(Dialect::Anthropic);
    }
    if !authorized(&headers, &cfg.token) {
        return auth_error(Dialect::Anthropic);
    }
    cfg.metrics.inc_requests();
    log_request(&cfg, "GET", "/v1/models", "", "", StatusCode::OK, Instant::now(), Some(0));
    axum::Json(models_list(&cfg.profile.models)).into_response()
}

/// Append one request log line when logging is enabled.
#[allow(clippy::too_many_arguments)]
fn log_request(
    cfg: &ProxyConfig,
    method: &str,
    route: &str,
    model_requested: &str,
    model_forwarded: &str,
    status: StatusCode,
    started: Instant,
    tokens_used: Option<u64>,
) {
    if let Some(path) = cfg.log_path.as_deref() {
        request_log::append_request(
            path,
            method,
            route,
            model_requested,
            model_forwarded,
            status.as_u16(),
            started.elapsed().as_millis() as u64,
            tokens_used.unwrap_or(0),
        );
    }
}

/// Read the inbound JSON body, limited to 64 MiB; errors use the inbound dialect shape.
async fn read_json(req: Request, dialect: Dialect) -> Result<Value, Response> {
    let bad = |message: &str| {
        (
            StatusCode::BAD_REQUEST,
            axum::Json(map_error_status(
                400,
                &json!({"error": {"message": message}}),
                dialect,
            )),
        )
            .into_response()
    };
    let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024 * 1024)
        .await
        .map_err(|_| bad("invalid request body"))?;
    serde_json::from_slice(&bytes).map_err(|_| bad("invalid JSON body"))
}

fn model_from_body(body: &Value) -> String {
    body.get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn prompt_guard(dialect: Dialect, headers: &HeaderMap, token: &str, metrics: &ProxyMetrics) -> Option<Response> {
    if !host_allowed(headers) {
        return Some(forbidden(dialect));
    }
    if !authorized(headers, token) {
        return Some(auth_error(dialect));
    }
    metrics.inc_requests();
    None
}

async fn handle_messages(State(cfg): State<SharedConfig>, req: Request) -> Response {
    let started = Instant::now();
    let headers = req.headers().clone();
    let dialect = Dialect::Anthropic;
    if let Some(resp) = prompt_guard(dialect, &headers, &cfg.token, &cfg.metrics) {
        return resp;
    }
    let mut body = match read_json(req, dialect).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let inbound_model = model_from_body(&body);
    let mapped = map_model(&cfg.profile.models, &inbound_model);
    let wants_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let inbound_version = headers
        .get("anthropic-version")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let inbound_beta = headers
        .get("anthropic-beta")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let resp = match cfg.profile.dialect {
        UpstreamDialect::Anthropic => {
            let is_hf = cfg
                .profile
                .base_url
                .to_ascii_lowercase()
                .contains("huggingface");
            if let Some(obj) = body.as_object_mut() {
                obj.insert("model".into(), json!(mapped));
                if is_hf && !obj.contains_key("max_tokens") {
                    obj.insert("max_tokens".into(), json!(8192));
                }
            }
            let url = endpoint(&cfg.profile.base_url, "/v1/messages");
            passthrough::forward_anthropic(
                &cfg,
                &url,
                body,
                wants_stream,
                inbound_version.as_deref(),
                inbound_beta.as_deref(),
            )
            .await
        }
        UpstreamDialect::OpenAiChat => {
            let chat_body = match anthropic_to_chat_request(&body, &mapped) {
                Ok(b) => b,
                Err(e) => {
                    cfg.metrics.inc_errors();
                    let resp = json_error(StatusCode::BAD_REQUEST, dialect, &e.to_string());
                    log_request(&cfg, "POST", "/v1/messages", &inbound_model, &mapped, StatusCode::BAD_REQUEST, started, None);
                    return resp;
                }
            };
            let url = endpoint(&cfg.profile.base_url, "/v1/chat/completions");
            if wants_stream {
                passthrough::forward_translated_chat_stream::<AnthropicChatAdapter>(&cfg, &url, chat_body).await
            } else {
                passthrough::forward_chat_json_to_anthropic(&cfg, &url, chat_body, &mapped).await
            }
        }
    };
    log_request(&cfg, "POST", "/v1/messages", &inbound_model, &mapped, resp.status(), started, None);
    resp
}

async fn handle_count_tokens(State(cfg): State<SharedConfig>, req: Request) -> Response {
    let started = Instant::now();
    let headers = req.headers().clone();
    let dialect = Dialect::Anthropic;
    if let Some(resp) = prompt_guard(dialect, &headers, &cfg.token, &cfg.metrics) {
        return resp;
    }
    let body = match read_json(req, dialect).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let approx = {
        let text = body.to_string();
        ((text.len() / 4).max(1)) as u64
    };
    let inbound_model = model_from_body(&body);
    let mapped = map_model(&cfg.profile.models, &inbound_model);
    let resp = match cfg.profile.dialect {
        UpstreamDialect::Anthropic => {
            let url = endpoint(&cfg.profile.base_url, "/v1/messages/count_tokens");
            let mut body = body;
            if let Some(obj) = body.as_object_mut() {
                obj.insert("model".into(), json!(mapped));
            }
            let inbound_version = headers
                .get("anthropic-version")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let inbound_beta = headers
                .get("anthropic-beta")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            passthrough::forward_count_tokens(
                &cfg,
                &url,
                body,
                approx,
                inbound_version.as_deref(),
                inbound_beta.as_deref(),
            )
            .await
        }
        UpstreamDialect::OpenAiChat => axum::Json(json!({"input_tokens": approx})).into_response(),
    };
    log_request(&cfg, "POST", "/v1/messages/count_tokens", &inbound_model, &mapped, resp.status(), started, None);
    resp
}

// ---------------------------------------------------------------------------
// Translation adapters for streams
// ---------------------------------------------------------------------------

/// Upstream OpenAI Chat SSE → inbound Anthropic SSE frames.
pub struct AnthropicChatAdapter;

impl passthrough::ChatStreamAdapter for AnthropicChatAdapter {
    const INBOUND: Dialect = Dialect::Anthropic;
    type State = StreamState;
    fn init(model: &str) -> Self::State {
        StreamState::new(model)
    }
    fn on_chunk(state: &mut Self::State, chunk: &Value) -> Vec<String> {
        chat_chunk_to_anthropic_events(chunk, state)
    }
    fn finish(state: &mut Self::State) -> Vec<String> {
        finish_anthropic_stream(state)
    }
}

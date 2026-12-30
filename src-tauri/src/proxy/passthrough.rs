//! Upstream forwarding: passthrough streams, translated streams, JSON calls.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::{stream, Stream, StreamExt};
use serde_json::{json, Value};

use crate::proxy::server::{ProxyConfig, ProxyMetrics};
use crate::proxy::sse::{format_sse, parse_sse_line};
use crate::proxy::{map_error_status, translate_anthropic as ta, Dialect};

const MAX_ERROR_BODY: usize = 64 * 1024;
const RETRY_DELAY: Duration = Duration::from_millis(250);
const MAX_RETRIES: usize = 2;

/// Build upstream headers: JSON content type + bearer provider key. Inbound
/// auth headers are never forwarded.
fn upstream_headers(
    provider_key: &str,
    anthropic: bool,
    inbound_anthropic_version: Option<&str>,
    inbound_anthropic_beta: Option<&str>,
) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Ok(v) = HeaderValue::from_str(&format!("Bearer {provider_key}")) {
        h.insert(header::AUTHORIZATION, v);
    }
    if anthropic {
        let version = inbound_anthropic_version
            .and_then(|v| HeaderValue::from_str(v).ok())
            .unwrap_or_else(|| HeaderValue::from_static("2023-06-01"));
        h.insert("anthropic-version", version);
        if let Some(beta) = inbound_anthropic_beta.and_then(|b| HeaderValue::from_str(b).ok()) {
            h.insert("anthropic-beta", beta);
        }
    }
    h
}

/// POST JSON to the upstream, retrying connect errors up to 2 times.
pub async fn send_with_retry(
    cfg: &ProxyConfig,
    url: &str,
    headers: &HeaderMap,
    body: &Value,
) -> Result<reqwest::Response, reqwest::Error> {
    let mut attempt = 0usize;
    loop {
        let req = cfg.upstream.post(url).headers(headers.clone()).json(body);
        match req.send().await {
            Ok(resp) => return Ok(resp),
            Err(e) if e.is_connect() && attempt < MAX_RETRIES => {
                attempt += 1;
                tokio::time::sleep(RETRY_DELAY).await;
            }
            Err(e) => return Err(e),
        }
    }
}

fn status_of(resp: &reqwest::Response) -> StatusCode {
    StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY)
}

fn connect_failure(cfg: &ProxyConfig, dialect: Dialect) -> Response {
    cfg.metrics.inc_errors();
    let body = map_error_status(
        StatusCode::BAD_GATEWAY.as_u16(),
        &json!({"error": {"message": "upstream request failed"}}),
        dialect,
    );
    (StatusCode::BAD_GATEWAY, axum::Json(body)).into_response()
}

/// Read a non-2xx upstream body (bounded) and render it in the inbound dialect.
async fn upstream_error_response(
    cfg: &ProxyConfig,
    dialect: Dialect,
    status: StatusCode,
    resp: reqwest::Response,
) -> Response {
    cfg.metrics.inc_errors();
    // Read incrementally, stopping once MAX_ERROR_BODY bytes are collected;
    // the remainder of the upstream body is dropped with the stream.
    let mut buf: Vec<u8> = Vec::new();
    let mut stream = resp.bytes_stream();
    while buf.len() < MAX_ERROR_BODY {
        match stream.next().await {
            Some(Ok(chunk)) => {
                let need = MAX_ERROR_BODY - buf.len();
                buf.extend_from_slice(&chunk[..chunk.len().min(need)]);
            }
            _ => break,
        }
    }
    drop(stream);
    let slice = &buf[..buf.len().min(MAX_ERROR_BODY)];
    let parsed: Value = serde_json::from_slice(slice).unwrap_or_else(|_| {
        json!({"error": {"message": String::from_utf8_lossy(slice).to_string()}})
    });
    let mapped = map_error_status(status.as_u16(), &parsed, dialect);
    (status, axum::Json(mapped)).into_response()
}

fn sse_response<S>(body: S) -> Response
where
    S: Stream<Item = Result<Bytes, std::convert::Infallible>> + Send + 'static,
{
    let mut resp = Response::new(Body::from_stream(body));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    resp
}

fn terminal_frame(dialect: Dialect) -> Bytes {
    match dialect {
        Dialect::Anthropic => format_sse("message_stop", r#"{"type":"message_stop"}"#),
        Dialect::OpenAiChat => Bytes::from_static(b"data: [DONE]\n\n"),
    }
}

fn error_frame(dialect: Dialect) -> Bytes {
    let data = match dialect {
        Dialect::Anthropic => {
            r#"{"type":"error","error":{"type":"api_error","message":"upstream stream error"}}"#
        }
        _ => r#"{"error":{"type":"api_error","message":"upstream stream error"}}"#,
    };
    format_sse("error", data)
}

fn is_error_payload(dialect: Dialect, event: Option<&str>, data: &str) -> Option<Value> {
    let parsed: Value = serde_json::from_str(data.trim()).ok()?;
    let is_error = match dialect {
        Dialect::Anthropic => {
            event == Some("error")
                || parsed.get("type").and_then(Value::as_str) == Some("error")
                || parsed.get("error").map(Value::is_object).unwrap_or(false)
        }
        _ => parsed.get("error").map(Value::is_object).unwrap_or(false),
    };
    if is_error {
        Some(parsed)
    } else {
        None
    }
}

/// Extract an HTTP-like status from an upstream error payload, defaulting to 500.
fn status_from_error(v: &Value) -> u16 {
    v.get("error")
        .and_then(|e| {
            e.get("code")
                .or_else(|| e.get("status"))
                .or_else(|| e.get("type"))
        })
        .or_else(|| v.get("status"))
        .and_then(|s| s.as_u64().or_else(|| s.as_str().and_then(|t| t.parse().ok())))
        .filter(|s| (400..=599).contains(s))
        .map(|s| s as u16)
        .unwrap_or(500)
}

fn is_terminal_payload(dialect: Dialect, event: Option<&str>, data: &str) -> bool {
    match dialect {
        Dialect::Anthropic => {
            event == Some("message_stop") || data.contains("\"message_stop\"")
        }
        Dialect::OpenAiChat => data.trim() == "[DONE]",
    }
}

/// Forward an upstream SSE stream raw, tracking terminal events so that a
/// truncated stream is closed with a synthesized terminal frame.
fn passthrough_stream(cfg: &ProxyConfig, dialect: Dialect, resp: reqwest::Response) -> Response {
    struct St {
        inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
        buf: Vec<u8>,
        saw_terminal: bool,
        errored: bool,
        pending: VecDeque<Bytes>,
        metrics: Arc<ProxyMetrics>,
    }
    let state = St {
        inner: Box::pin(resp.bytes_stream()),
        buf: Vec::new(),
        saw_terminal: false,
        errored: false,
        pending: VecDeque::new(),
        metrics: cfg.metrics.clone(),
    };
    let out = stream::unfold(state, move |mut st| async move {
        loop {
            if let Some(chunk) = st.pending.pop_front() {
                return Some((Ok::<Bytes, std::convert::Infallible>(chunk), st));
            }
            match st.inner.next().await {
                Some(Ok(chunk)) => {
                    st.buf.extend_from_slice(&chunk);
                    while let Some(ev) = parse_sse_line(&mut st.buf) {
                        if is_error_payload(dialect, ev.event.as_deref(), &ev.data).is_some() {
                            // Upstream error event is terminal: do not synthesize message_stop after it.
                            st.saw_terminal = true;
                            st.metrics.inc_errors();
                        }
                        if is_terminal_payload(dialect, ev.event.as_deref(), &ev.data) {
                            st.saw_terminal = true;
                        }
                    }
                    return Some((Ok(chunk), st));
                }
                Some(Err(_)) => {
                    if !st.errored {
                        st.errored = true;
                        st.metrics.inc_errors();
                        st.pending.push_back(error_frame(dialect));
                    }
                    // The error frame is terminal; do not synthesize message_stop.
                    st.saw_terminal = true;
                }
                None => {
                    if !st.saw_terminal {
                        // A terminal event may sit in an unterminated trailing buffer.
                        let tail = String::from_utf8_lossy(&st.buf).to_string();
                        st.saw_terminal = true;
                        if !is_terminal_payload(dialect, None, &tail) {
                            st.pending.push_back(terminal_frame(dialect));
                            continue;
                        }
                    }
                    return None;
                }
            }
        }
    });
    sse_response(out)
}

async fn forward_passthrough_response(
    cfg: &ProxyConfig,
    dialect: Dialect,
    resp: reqwest::Response,
    wants_stream: bool,
) -> Response {
    let status = status_of(&resp);
    if !status.is_success() {
        return upstream_error_response(cfg, dialect, status, resp).await;
    }
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let is_sse =
        wants_stream && (content_type.contains("text/event-stream") || content_type.is_empty());
    if is_sse {
        return passthrough_stream(cfg, dialect, resp);
    }
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(_) => return connect_failure(cfg, dialect),
    };
    let ct = if content_type.is_empty() {
        "application/json"
    } else {
        content_type.as_str()
    };
    let mut out = Response::new(Body::from(bytes));
    if let Ok(v) = HeaderValue::from_str(ct) {
        out.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    *out.status_mut() = status;
    out
}

/// Passthrough forwarding for inbound Anthropic requests (upstream Anthropic).
pub async fn forward_anthropic(
    cfg: &ProxyConfig,
    url: &str,
    body: Value,
    wants_stream: bool,
    anthropic_version: Option<&str>,
    anthropic_beta: Option<&str>,
) -> Response {
    let dialect = Dialect::Anthropic;
    let headers = upstream_headers(&cfg.provider_key, true, anthropic_version, anthropic_beta);
    match send_with_retry(cfg, url, &headers, &body).await {
        Ok(resp) => forward_passthrough_response(cfg, dialect, resp, wants_stream).await,
        Err(_) => connect_failure(cfg, dialect),
    }
}

// ---------------------------------------------------------------------------
// Translated streams
// ---------------------------------------------------------------------------

/// Adapter from OpenAI Chat streaming chunks to inbound dialect frames.
pub trait ChatStreamAdapter {
    const INBOUND: Dialect;
    type State: Send + 'static;
    fn init(model: &str) -> Self::State;
    fn on_chunk(state: &mut Self::State, chunk: &Value) -> Vec<String>;
    fn finish(state: &mut Self::State) -> Vec<String>;
}

/// Generic engine for translated SSE streams. `parse` converts one complete
/// upstream SSE event into frames; `finish` yields closing frames.
struct TranslatedState {
    buf: Vec<u8>,
    finished: bool,
    errored: bool,
    pending: VecDeque<Bytes>,
    metrics: Arc<ProxyMetrics>,
}

fn make_translated_stream<F, G>(
    cfg: &ProxyConfig,
    dialect: Dialect,
    resp: reqwest::Response,
    parse: F,
    finish: G,
) -> Response
where
    F: FnMut(&str, &Value) -> Vec<String> + Send + 'static,
    G: FnMut() -> Vec<String> + Send + 'static,
{
    let state = TranslatedState {
        buf: Vec::new(),
        finished: false,
        errored: false,
        pending: VecDeque::new(),
        metrics: cfg.metrics.clone(),
    };
    let inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>> =
        Box::pin(resp.bytes_stream());
    struct Run {
        inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
        st: TranslatedState,
        parse: Box<dyn FnMut(&str, &Value) -> Vec<String> + Send>,
        finish: Box<dyn FnMut() -> Vec<String> + Send>,
    }
    let run = Run {
        inner,
        st: state,
        parse: Box::new(parse),
        finish: Box::new(finish),
    };
    let out = stream::unfold(run, move |mut run| async move {
        loop {
            if let Some(chunk) = run.st.pending.pop_front() {
                return Some((Ok::<Bytes, std::convert::Infallible>(chunk), run));
            }
            match run.inner.next().await {
                Some(Ok(chunk)) => {
                    run.st.buf.extend_from_slice(&chunk);
                    let mut produced = false;
                    while let Some(ev) = parse_sse_line(&mut run.st.buf) {
                        let data = ev.data.trim();
                        if data.is_empty() {
                            continue;
                        }
                        if data == "[DONE]" {
                            if !run.st.finished {
                                run.st.finished = true;
                                for f in (run.finish)() {
                                    run.st.pending.push_back(Bytes::from(f));
                                }
                            }
                            continue;
                        }
                        match serde_json::from_str::<Value>(data) {
                            Ok(v) => {
                                if run.st.finished {
                                    continue;
                                }
                                let event = ev.event.clone().unwrap_or_default();
                                if is_error_payload(dialect, ev.event.as_deref(), data).is_some() {
                                    // Upstream error frame: render it in the inbound dialect and stop.
                                    run.st.finished = true;
                                    run.st.metrics.inc_errors();
                                    let mapped = map_error_status(status_from_error(&v), &v, dialect);
                                    let text = serde_json::to_string(&mapped)
                                        .unwrap_or_else(|_| "{}".to_string());
                                    run.st.pending.push_back(format_sse("error", &text));
                                    produced = true;
                                    continue;
                                }
                                for f in (run.parse)(&event, &v) {
                                    if f.ends_with("\"message_stop\"}\n\n")
                                        || f.starts_with("event: message_stop")
                                    {
                                        run.st.finished = true;
                                    }
                                    run.st.pending.push_back(Bytes::from(f));
                                }
                                produced = true;
                            }
                            Err(_) => {}
                        }
                    }
                    if let Some(chunk) = run.st.pending.pop_front() {
                        return Some((Ok(chunk), run));
                    }
                    if produced {
                        // Frames were generated but drained; loop to read more.
                        continue;
                    }
                    // Chunk carried only partial data; read on.
                }
                Some(Err(_)) => {
                    if !run.st.errored {
                        run.st.errored = true;
                        run.st.metrics.inc_errors();
                        run.st.pending.push_back(error_frame(dialect));
                    }
                    // The error frame is terminal; do not emit a success terminal.
                    run.st.finished = true;
                }
                None => {
                    if !run.st.finished {
                        run.st.finished = true;
                        for f in (run.finish)() {
                            run.st.pending.push_back(Bytes::from(f));
                        }
                        continue;
                    }
                    return None;
                }
            }
        }
    });
    sse_response(out)
}

/// Forward a Chat Completions upstream stream, translating each chunk.
pub async fn forward_translated_chat_stream<A: ChatStreamAdapter>(
    cfg: &ProxyConfig,
    url: &str,
    body: Value,
) -> Response {
    let headers = upstream_headers(&cfg.provider_key, false, None, None);
    let resp = match send_with_retry(cfg, url, &headers, &body).await {
        Ok(r) => r,
        Err(_) => return connect_failure(cfg, A::INBOUND),
    };
    let status = status_of(&resp);
    if !status.is_success() {
        return upstream_error_response(cfg, A::INBOUND, status, resp).await;
    }
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    // Share one state between parse and finish via Arc.
    let shared = Arc::new(std::sync::Mutex::new(A::init(&model)));
    let parse_shared = shared.clone();
    make_translated_stream(
        cfg,
        A::INBOUND,
        resp,
        move |_event, v| {
            let mut st = parse_shared.lock().unwrap();
            A::on_chunk(&mut st, v)
        },
        move || {
            let mut st = shared.lock().unwrap();
            A::finish(&mut st)
        },
    )
}

// ---------------------------------------------------------------------------
// Non-streaming translated JSON
// ---------------------------------------------------------------------------

/// Read a successful JSON response body; on failure hand back an error response.
async fn read_upstream_json(
    cfg: &ProxyConfig,
    dialect: Dialect,
    resp: reqwest::Response,
) -> Result<Value, Response> {
    let status = status_of(&resp);
    if !status.is_success() {
        return Err(upstream_error_response(cfg, dialect, status, resp).await);
    }
    match resp.json::<Value>().await {
        Ok(v) => Ok(v),
        Err(_) => Err(connect_failure(cfg, dialect)),
    }
}

/// Chat upstream JSON → Anthropic message for an Anthropic inbound request.
pub async fn forward_chat_json_to_anthropic(
    cfg: &ProxyConfig,
    url: &str,
    body: Value,
    mapped_model: &str,
) -> Response {
    let dialect = Dialect::Anthropic;
    let headers = upstream_headers(&cfg.provider_key, false, None, None);
    let resp = match send_with_retry(cfg, url, &headers, &body).await {
        Ok(r) => r,
        Err(_) => return connect_failure(cfg, dialect),
    };
    match read_upstream_json(cfg, dialect, resp).await {
        Ok(v) => axum::Json(ta::chat_response_to_anthropic_message(&v, mapped_model)).into_response(),
        Err(r) => r,
    }
}

/// Passthrough count_tokens for Anthropic upstreams; falls back to an estimate.
pub async fn forward_count_tokens(
    cfg: &ProxyConfig,
    url: &str,
    body: Value,
    approx: u64,
    anthropic_version: Option<&str>,
    anthropic_beta: Option<&str>,
) -> Response {
    let headers = upstream_headers(&cfg.provider_key, true, anthropic_version, anthropic_beta);
    match send_with_retry(cfg, url, &headers, &body).await {
        Ok(resp) => {
            let status = status_of(&resp);
            if status.is_success() {
                match resp.json::<Value>().await {
                    Ok(v) => axum::Json(v).into_response(),
                    Err(_) => axum::Json(json!({"input_tokens": approx})).into_response(),
                }
            } else {
                // Fall back to the estimate rather than failing the route.
                cfg.metrics.inc_errors();
                axum::Json(json!({"input_tokens": approx})).into_response()
            }
        }
        Err(_) => {
            cfg.metrics.inc_errors();
            axum::Json(json!({"input_tokens": approx})).into_response()
        }
    }
}

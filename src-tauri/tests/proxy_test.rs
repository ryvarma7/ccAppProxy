use std::fs;
mod support;

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use ccappproxy_lib::config::{Profile, UpstreamDialect};
use ccappproxy_lib::models::{find_claude_model, ModelMapping};
use ccappproxy_lib::proxy::server::{
    default_upstream_client, start_proxy, ProxyConfig, ProxyHandle, ProxyMetrics,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

const TOKEN: &str = "tok-local";

fn profile(base_url: String, dialect: UpstreamDialect) -> Profile {
    Profile {
        id: "p1".into(),
        name: "Mock".into(),
        base_url,
        dialect,
        models: ModelMapping {
            main: "target:cheapest".into(),
            background: None,
            subagent: None,
        },
    }
}

async fn spawn_proxy(base_url: String, dialect: UpstreamDialect) -> ProxyHandle {
    let cfg = ProxyConfig {
        port: 0,
        token: TOKEN.into(),
        profile: profile(base_url, dialect),
        provider_key: "sk-test".into(),
        upstream: default_upstream_client(),
        metrics: Arc::new(ProxyMetrics::default()),
        log_path: None,
        selected_claude_model: find_claude_model("claude-opus-5-6"),
    };
    start_proxy(cfg).await.expect("start_proxy")
}

fn url(handle: &ProxyHandle, path: &str) -> String {
    format!("http://{}{}", handle.addr, path)
}

async fn read_sse_event(
    stream: &mut (impl futures_util::Stream<Item = Result<axum::body::Bytes, reqwest::Error>> + Unpin),
    buf: &mut Vec<u8>,
) -> Option<(String, String)> {
    loop {
        if let Some(ev) = ccappproxy_lib::proxy::sse::parse_sse_line(buf) {
            let event = ev.event.unwrap_or_default();
            return Some((event, ev.data));
        }
        let chunk = stream.next().await?.ok()?;
        buf.extend_from_slice(&chunk);
    }
}

// (a)
#[tokio::test]
async fn a_401_without_token() {
    let handle = spawn_proxy("http://127.0.0.1:1".into(), UpstreamDialect::Anthropic).await;
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new().get(url(&handle, "/v1/models")).send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 401);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "authentication_error");
    let _ = handle.shutdown.send(());
}

// (b)
#[derive(Clone, Default)]
struct Seen {
    headers: Arc<Mutex<Option<HeaderMap>>>,
    body: Arc<Mutex<Option<Value>>>,
}

#[tokio::test]
async fn b_passthrough_messages_rewrites_model_and_auth() {
    let seen = Seen::default();
    let seen_handler = seen.clone();
    let app = Router::new().route(
        "/huggingface/v1/messages",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let seen = seen_handler.clone();
            async move {
                *seen.headers.lock().unwrap() = Some(headers);
                *seen.body.lock().unwrap() = Some(body);
                Json(json!({
                    "id": "m",
                    "type": "message",
                    "content": [{"type": "text", "text": "hi"}],
                    "stop_reason": "end_turn"
                }))
            }
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(format!("{base}/huggingface"), UpstreamDialect::Anthropic).await;

    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(url(&handle, "/claude-desktop/v1/messages"))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .header("x-api-key", "sk-inbound-should-be-stripped")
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
    assert_eq!(body["id"], "m");
    assert_eq!(body["content"][0]["text"], "hi");

    let headers = seen.headers.lock().unwrap().clone().unwrap();
    let sent = seen.body.lock().unwrap().clone().unwrap();
    assert_eq!(sent["model"], "target:cheapest");
    assert_eq!(sent["max_tokens"], 8192);
    assert_eq!(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        Some("Bearer sk-test")
    );
    assert!(headers.get("x-api-key").is_none());
    assert_eq!(
        headers.get("anthropic-version").and_then(|v| v.to_str().ok()),
        Some("2023-06-01")
    );
    let _ = handle.shutdown.send(());
}

// (c)
#[tokio::test]
async fn c_upstream_429_maps_without_key_leak() {
    let app = Router::new().route(
        "/v1/messages",
        post(|| async {
            (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({"error": {"message": "rate limited Bearer sk-test"}})),
            )
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;

    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(url(&handle, "/v1/messages"))
            .header("x-api-key", TOKEN)
            .json(&json!({
                "model": "claude-sonnet-4-5",
                "max_tokens": 100,
                "messages": [{"role": "user", "content": "hello"}]
            }))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 429);
    let text = resp.text().await.unwrap();
    assert!(!text.contains("sk-test"), "leaked key: {text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "rate_limit_error");
    let _ = handle.shutdown.send(());
}

// (d)
#[tokio::test]
async fn d_streaming_flushes_message_start_before_upstream_finishes() {
    let gate = Arc::new(Notify::new());
    let gate_handler = gate.clone();
    let app = Router::new().route(
        "/v1/messages",
        post(move || {
            let gate = gate_handler.clone();
            async move {
                let stream = async_stream_fn(gate);
                Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;

    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(url(&handle, "/v1/messages"))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .json(&json!({
                "model": "claude-sonnet-4-5",
                "max_tokens": 100,
                "stream": true,
                "messages": [{"role": "user", "content": "hello"}]
            }))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 200);
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    let first = tokio::time::timeout(Duration::from_secs(2), read_sse_event(&mut stream, &mut buf))
        .await
        .expect("first frame must flush before upstream finishes")
        .expect("first frame");
    assert!(first.1.contains("message_start") || first.0 == "message_start", "{first:?}");

    gate.notify_one();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut saw_stop = false;
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), read_sse_event(&mut stream, &mut buf)).await {
            Ok(Some((ev, data))) => {
                if ev == "message_stop" || data.contains("message_stop") {
                    saw_stop = true;
                    break;
                }
            }
            _ => break,
        }
    }
    assert!(saw_stop, "expected message_stop");
    let _ = handle.shutdown.send(());
}

fn async_stream_fn(
    gate: Arc<Notify>,
) -> impl futures_util::Stream<Item = Result<axum::body::Bytes, std::io::Error>> + Send + 'static {
    futures_util::stream::unfold(0u8, move |step| {
        let gate = gate.clone();
        async move {
            match step {
                0 => Some((
                    Ok(axum::body::Bytes::from(
                        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\"}}\n\n",
                    )),
                    1,
                )),
                1 => {
                    gate.notified().await;
                    Some((
                        Ok(axum::body::Bytes::from(
                            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}\n\n",
                        )),
                        2,
                    ))
                }
                2 => Some((
                    Ok(axum::body::Bytes::from(
                        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                    )),
                    3,
                )),
                _ => None,
            }
        }
    })
}

// (e)
#[tokio::test]
async fn e_mid_stream_close_emits_terminal_event() {
    let app = Router::new().route(
        "/v1/messages",
        post(|| async {
            let chunks: Vec<Result<axum::body::Bytes, std::io::Error>> = vec![
                Ok(axum::body::Bytes::from(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\"}}\n\n",
                )),
                Ok(axum::body::Bytes::from(
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"partial\"}}\n\n",
                )),
            ];
            let stream = futures_util::stream::iter(chunks);
            Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from_stream(stream))
                .unwrap()
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;

    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(url(&handle, "/v1/messages"))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .json(&json!({
                "model": "claude-sonnet-4-5",
                "max_tokens": 100,
                "stream": true,
                "messages": [{"role": "user", "content": "hello"}]
            }))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    let mut saw_stop = false;
    while let Ok(Some((ev, data))) =
        tokio::time::timeout(Duration::from_secs(3), read_sse_event(&mut stream, &mut buf)).await
    {
        if ev == "message_stop" || data.contains("message_stop") {
            saw_stop = true;
            break;
        }
    }
    assert!(saw_stop, "expected synthesized terminal event");
    let _ = handle.shutdown.send(());
}

// (f)
#[tokio::test]
async fn f_anthropic_inbound_to_chat_upstream_translates_both_ways() {
    let seen = Seen::default();
    let seen_handler = seen.clone();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let seen = seen_handler.clone();
            async move {
                *seen.headers.lock().unwrap() = Some(headers);
                *seen.body.lock().unwrap() = Some(body);
                let chunks = [
                    r#"{"id":"c1","object":"chat.completion.chunk","model":"target:cheapest","choices":[{"index":0,"delta":{"role":"assistant","content":"Hel"},"finish_reason":null}]}"#,
                    r#"{"id":"c1","object":"chat.completion.chunk","model":"target:cheapest","choices":[{"index":0,"delta":{"content":"lo"},"finish_reason":null}]}"#,
                    r#"{"id":"c1","object":"chat.completion.chunk","model":"target:cheapest","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"get_weather","arguments":"{\"city\":"}}]},"finish_reason":null}]}"#,
                    r#"{"id":"c1","object":"chat.completion.chunk","model":"target:cheapest","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Paris\"}"}}]},"finish_reason":null}]}"#,
                    r#"{"id":"c1","object":"chat.completion.chunk","model":"target:cheapest","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
                    "[DONE]",
                ];
                let body_text: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
                Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from(body_text))
                    .unwrap()
            }
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::OpenAiChat).await;

    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(url(&handle, "/v1/messages"))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .json(&json!({
                "model": "claude-sonnet-4-5",
                "max_tokens": 500,
                "stream": true,
                "messages": [{"role": "user", "content": "weather?"}],
                "tools": [{"name": "get_weather", "description": "w", "input_schema": {"type": "object", "properties": {"city": {"type": "string"}}}}]
            }))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 200);
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    let mut events: Vec<(String, Value)> = Vec::new();
    while let Ok(Some((ev, data))) =
        tokio::time::timeout(Duration::from_secs(3), read_sse_event(&mut stream, &mut buf)).await
    {
        let v: Value = serde_json::from_str(&data).unwrap_or_else(|e| panic!("bad json {data}: {e}"));
        events.push((ev, v));
        if events.last().map(|(e, _)| e == "message_stop").unwrap_or(false) {
            break;
        }
    }

    let sent = seen.body.lock().unwrap().clone().unwrap();
    assert_eq!(sent["model"], "target:cheapest");
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["messages"][0]["content"], "weather?");
    assert!(sent["tools"].is_array());

    let names: Vec<&str> = events.iter().map(|(e, _)| e.as_str()).collect();
    assert!(names.contains(&"message_start"), "{names:?}");
    let text: String = events
        .iter()
        .filter(|(e, _)| e == "content_block_delta")
        .filter_map(|(_, v)| v["delta"]["text"].as_str().map(|s| s.to_string()))
        .collect();
    assert_eq!(text, "Hello");
    assert!(events.iter().any(|(e, v)| {
        e == "content_block_start" && v["content_block"]["type"] == "tool_use" && v["content_block"]["name"] == "get_weather"
    }));
    let partial: String = events
        .iter()
        .filter(|(e, _)| e == "content_block_delta")
        .filter_map(|(_, v)| v["delta"]["partial_json"].as_str().map(|s| s.to_string()))
        .collect();
    assert_eq!(partial, "{\"city\":\"Paris\"}");
    let delta = events.iter().find(|(e, _)| e == "message_delta").expect("message_delta");
    assert_eq!(delta.1["delta"]["stop_reason"], "tool_use");
    assert!(names.contains(&"message_stop"), "{names:?}");
    let _ = handle.shutdown.send(());
}

// (g)
#[tokio::test]
async fn g_v1_models_lists_mapped_model() {
    let handle = spawn_proxy("http://127.0.0.1:1".into(), UpstreamDialect::Anthropic).await;
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .get(url(&handle, "/v1/models"))
            .header("x-api-key", TOKEN)
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["object"], "list");
    assert_eq!(body["data"][0]["id"], "target:cheapest");
    assert_eq!(body["data"][0]["object"], "model");
    let _ = handle.shutdown.send(());
}

// (h)
#[tokio::test]
async fn h_non_loopback_host_rejected() {
    let handle = spawn_proxy("http://127.0.0.1:1".into(), UpstreamDialect::Anthropic).await;
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(url(&handle, "/v1/messages"))
            .header("Host", "evil.com")
            .header("Authorization", format!("Bearer {TOKEN}"))
            .json(&json!({"model": "x", "max_tokens": 10, "messages": []}))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 403);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["type"], "error");
    let _ = handle.shutdown.send(());
}

// (j)
#[tokio::test]
async fn j_health_needs_no_auth() {
    let handle = spawn_proxy("http://127.0.0.1:1".into(), UpstreamDialect::Anthropic).await;
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new().get(url(&handle, "/health")).send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.text().await.unwrap(), "ok");
    let _ = handle.shutdown.send(());
}

// Extra: completed passthrough stream must not duplicate message_stop.
#[tokio::test]
async fn k_passthrough_stream_does_not_duplicate_terminal() {
    let app = Router::new().route(
        "/v1/messages",
        post(|| async {
            Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                ))
                .unwrap()
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(url(&handle, "/v1/messages"))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .json(&json!({"model": "m", "max_tokens": 10, "stream": true, "messages": []}))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    let text = tokio::time::timeout(Duration::from_secs(3), resp.text())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(text.matches("event: message_stop").count(), 1, "{text}");
    let _ = handle.shutdown.send(());
}

// Extra: translated Chat stream that closes without finish_reason still
// terminates with message_delta + message_stop.
#[tokio::test]
async fn l_translated_chat_stream_truncated_emits_finish() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from(
                    "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
                ))
                .unwrap()
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::OpenAiChat).await;
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({"model": "m", "max_tokens": 10, "stream": true, "messages": []}))
        .send()
        .await
        .unwrap();
    let text = tokio::time::timeout(Duration::from_secs(3), resp.text())
        .await
        .unwrap()
        .unwrap();
    assert!(text.contains("event: message_start"), "{text}");
    assert!(text.contains("event: message_delta"), "{text}");
    assert!(text.contains("event: message_stop"), "{text}");
    let _ = handle.shutdown.send(());
}

// Extra: metrics count requests and errors.
#[tokio::test]
async fn m_metrics_count_requests_and_errors() {
    let app = Router::new().route(
        "/v1/messages",
        post(|| async { StatusCode::BAD_GATEWAY }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let metrics = Arc::new(ProxyMetrics::default());
    let cfg = ProxyConfig {
        port: 0,
        token: TOKEN.into(),
        profile: profile(base, UpstreamDialect::Anthropic),
        provider_key: "sk-test".into(),
        upstream: default_upstream_client(),
        metrics: metrics.clone(),
        log_path: None,
        selected_claude_model: find_claude_model("claude-opus-5-6"),
    };
    let handle = start_proxy(cfg).await.unwrap();
    let _ = reqwest::Client::new().get(url(&handle, "/health")).send().await;
    assert_eq!(metrics.requests.load(std::sync::atomic::Ordering::Relaxed), 0);
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({"model": "m", "max_tokens": 10, "messages": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 502);
    assert_eq!(metrics.requests.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(metrics.errors.load(std::sync::atomic::Ordering::Relaxed), 1);
    let _ = handle.shutdown.send(());
}

// Extra: token compare is exact byte match (case sensitive); Bearer scheme is not.
#[tokio::test]
async fn o_token_exact_case_and_bearer_scheme_case_insensitive() {
    let handle = spawn_proxy("http://127.0.0.1:1".into(), UpstreamDialect::Anthropic).await;
    let wrong_case = TOKEN.to_uppercase();
    assert_ne!(wrong_case, TOKEN);
    let c = reqwest::Client::new();
    let resp = c
        .get(url(&handle, "/v1/models"))
        .header("Authorization", format!("Bearer {wrong_case}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    let resp = c
        .get(url(&handle, "/v1/models"))
        .header("x-api-key", wrong_case)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    // lowercase "bearer" scheme still accepted
    let resp = c
        .get(url(&handle, "/v1/models"))
        .header("Authorization", format!("bearer {TOKEN}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let _ = handle.shutdown.send(());
}

// Extra: inbound anthropic-version is forwarded; default only when absent.
#[tokio::test]
async fn p_anthropic_version_preserved_when_inbound_supplies_it() {
    let seen = Seen::default();
    let seen_handler = seen.clone();
    let app = Router::new().route(
        "/v1/messages",
        post(move |headers: HeaderMap| {
            let seen = seen_handler.clone();
            async move {
                *seen.headers.lock().unwrap() = Some(headers);
                Json(json!({"id": "m", "type": "message", "content": [], "stop_reason": "end_turn"}))
            }
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("anthropic-version", "2024-01-01")
        .json(&json!({"model": "m", "max_tokens": 10, "messages": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let headers = seen.headers.lock().unwrap().clone().unwrap();
    assert_eq!(
        headers.get("anthropic-version").and_then(|v| v.to_str().ok()),
        Some("2024-01-01")
    );
    let _ = handle.shutdown.send(());
}

// Extra: max_tokens default only injected for Hugging Face base URLs.
#[tokio::test]
async fn q_max_tokens_not_injected_for_non_hf() {
    let seen = Seen::default();
    let seen_handler = seen.clone();
    let app = Router::new().route(
        "/v1/messages",
        post(move |Json(body): Json<Value>| {
            let seen = seen_handler.clone();
            async move {
                *seen.body.lock().unwrap() = Some(body);
                Json(json!({"id": "m", "type": "message", "content": [], "stop_reason": "end_turn"}))
            }
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    assert!(!base.contains("huggingface"));
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({"model": "m", "messages": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let sent = seen.body.lock().unwrap().clone().unwrap();
    assert!(sent.get("max_tokens").is_none(), "max_tokens injected: {sent}");
    let _ = handle.shutdown.send(());
}

// Extra: oversized upstream error body still maps cleanly (capped read).
#[tokio::test]
async fn r_oversized_error_body_handled() {
    let big = "x".repeat(200 * 1024);
    let payload = json!({"error": {"message": big}}).to_string();
    let app = Router::new().route(
        "/v1/messages",
        post(move || {
            let payload = payload.clone();
            async move {
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    payload,
                )
            }
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        reqwest::Client::new()
            .post(url(&handle, "/v1/messages"))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .json(&json!({"model": "m", "max_tokens": 10, "messages": []}))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(resp.status(), 429);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "rate_limit_error");
    let _ = handle.shutdown.send(());
}

async fn spawn_proxy_with(cfg_fn: impl FnOnce(&mut ProxyConfig)) -> (ProxyHandle, Arc<ProxyMetrics>) {
    let mut cfg = ProxyConfig {
        port: 0,
        token: TOKEN.into(),
        profile: profile("http://127.0.0.1:1".into(), UpstreamDialect::Anthropic),
        provider_key: "sk-test".into(),
        upstream: default_upstream_client(),
        metrics: Arc::new(ProxyMetrics::default()),
        log_path: None,
        selected_claude_model: find_claude_model("claude-opus-5-6"),
    };
    cfg_fn(&mut cfg);
    let metrics = cfg.metrics.clone();
    (start_proxy(cfg).await.unwrap(), metrics)
}

#[tokio::test]
async fn claude_desktop_models_route_returns_mapped_model_with_token() {
    let (handle, _) = spawn_proxy_with(|_| {}).await;
    let resp = reqwest::Client::new()
        .get(url(&handle, "/claude-desktop/v1/models"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    // Claude Desktop discovery only accepts Claude-family IDs; the proxy
    // advertises the alias and maps it to the profile's Main model.
    assert_eq!(body["data"][0]["id"], "claude-opus-5-6");
    assert_eq!(body["data"][0]["anthropic_family_tier"], "opus");
    assert_eq!(body["data"][0]["display_name"], "Opus 5.6");
    assert_eq!(body["data"][0]["labelOverride"], "Opus 5.6");
    assert_eq!(body["has_more"], false);
    let resp = reqwest::Client::new()
        .get(url(&handle, "/claude-desktop/v1/models"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    let _ = handle.shutdown.send(());
}

#[tokio::test]
async fn claude_desktop_models_route_advertises_selected_model() {
    let (handle, _) = spawn_proxy_with(|cfg| {
        cfg.selected_claude_model = find_claude_model("claude-sonnet-5-6");
    })
    .await;
    let resp = reqwest::Client::new()
        .get(url(&handle, "/claude-desktop/v1/models"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["data"][0]["id"], "claude-sonnet-5-6");
    assert_eq!(body["data"][0]["display_name"], "Sonnet 5.6");
    assert_eq!(body["data"][0]["labelOverride"], "Sonnet 5.6");
    assert_eq!(body["data"][0]["anthropic_family_tier"], "sonnet");
    let _ = handle.shutdown.send(());
}

#[tokio::test]
async fn chat_upstream_error_chunk_emits_anthropic_error_and_no_message_stop() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from(
                    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\ndata: {\"error\":{\"message\":\"quota exceeded Bearer sk-secret\",\"type\":\"rate_limit_error\",\"code\":429}}\n\n",
                ))
                .unwrap()
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let mut cfg = ProxyConfig {
        port: 0,
        token: TOKEN.into(),
        profile: profile(base, UpstreamDialect::OpenAiChat),
        provider_key: "sk-test".into(),
        upstream: default_upstream_client(),
        metrics: Arc::new(ProxyMetrics::default()),
        log_path: None,
        selected_claude_model: find_claude_model("claude-opus-5-6"),
    };
    cfg.port = 0;
    let handle = start_proxy(cfg).await.unwrap();
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({"model": "m", "max_tokens": 10, "stream": true, "messages": []}))
        .send()
        .await
        .unwrap();
    let text = tokio::time::timeout(Duration::from_secs(3), resp.text())
        .await
        .unwrap()
        .unwrap();
    assert!(text.contains("event: error"), "{text}");
    assert!(text.contains("\"rate_limit_error\""), "{text}");
    assert!(!text.contains("sk-secret"), "{text}");
    assert!(!text.contains("message_stop"), "error must terminate without synthesized message_stop: {text}");
    let _ = handle.shutdown.send(());
}

#[tokio::test]
async fn passthrough_anthropic_error_event_is_terminal() {
    let app = Router::new().route(
        "/v1/messages",
        post(|| async {
            Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\"}}\n\nevent: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"busy\"}}\n\n",
                ))
                .unwrap()
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({"model": "m", "max_tokens": 10, "stream": true, "messages": []}))
        .send()
        .await
        .unwrap();
    let text = tokio::time::timeout(Duration::from_secs(3), resp.text())
        .await
        .unwrap()
        .unwrap();
    assert!(text.contains("event: error"), "{text}");
    assert!(!text.contains("message_stop"), "{text}");
    let _ = handle.shutdown.send(());
}

#[tokio::test]
async fn request_log_written_without_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let log_path = dir.path().join("logs").join("proxy.log");
    let app = Router::new().route(
        "/v1/messages",
        post(|| async { Json(json!({"id": "m", "type": "message", "content": [], "stop_reason": "end_turn"})) }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let cfg = ProxyConfig {
        port: 0,
        token: TOKEN.into(),
        profile: profile(base, UpstreamDialect::Anthropic),
        provider_key: "sk-test".into(),
        upstream: default_upstream_client(),
        metrics: Arc::new(ProxyMetrics::default()),
        log_path: Some(log_path.clone()),
        selected_claude_model: find_claude_model("claude-opus-5-6"),
    };
    let handle = start_proxy(cfg).await.unwrap();
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({"model": "claude-sonnet-4-5", "max_tokens": 10, "messages": [{"role":"user","content":"secret prompt body"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let text = fs::read_to_string(&log_path).unwrap();
    assert!(text.contains("POST /v1/messages"), "{text}");
    assert!(text.contains("model_requested=claude-sonnet-4-5"), "{text}");
    assert!(text.contains("model_forwarded=target:cheapest"), "{text}");
    assert!(text.contains("status=200"), "{text}");
    assert!(!text.contains("sk-test"), "{text}");
    assert!(!text.contains(TOKEN), "{text}");
    assert!(!text.contains("secret prompt body"), "{text}");
    let _ = handle.shutdown.send(());
}

#[tokio::test]
async fn read_json_400_uses_inbound_dialect_shape() {
    let handle = spawn_proxy("http://127.0.0.1:1".into(), UpstreamDialect::Anthropic).await;
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body("{not json")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "invalid_request_error");
    let _ = handle.shutdown.send(());
}

#[tokio::test]
async fn count_tokens_fallback_increments_errors() {
    let app = Router::new().route(
        "/v1/messages/count_tokens",
        post(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let (handle, metrics) = spawn_proxy_with(|cfg| {
        cfg.profile = profile(base, UpstreamDialect::Anthropic);
    })
    .await;
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages/count_tokens"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({"model": "m", "messages": [{"role":"user","content":"hello"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(metrics.errors.load(std::sync::atomic::Ordering::Relaxed), 1);
    let _ = handle.shutdown.send(());
}


// Extra: anthropic-beta is forwarded to Anthropic upstreams, not to Chat.
#[tokio::test]
async fn s_anthropic_beta_preserved_for_anthropic_upstream() {
    let seen = Seen::default();
    let seen_handler = seen.clone();
    let app = Router::new().route(
        "/v1/messages",
        post(move |headers: HeaderMap| {
            let seen = seen_handler.clone();
            async move {
                *seen.headers.lock().unwrap() = Some(headers);
                Json(json!({"id": "m", "type": "message", "content": [], "stop_reason": "end_turn"}))
            }
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::Anthropic).await;
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("anthropic-beta", "prompt-caching-2024-07-31")
        .json(&json!({"model": "m", "max_tokens": 10, "messages": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let headers = seen.headers.lock().unwrap().clone().unwrap();
    assert_eq!(
        headers.get("anthropic-beta").and_then(|v| v.to_str().ok()),
        Some("prompt-caching-2024-07-31")
    );
    let _ = handle.shutdown.send(());
}

// Extra: translated Chat stream broken mid-way emits error frame, no message_stop.
#[tokio::test]
async fn t_translated_chat_stream_broken_emits_error_no_message_stop() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            let stream = futures_util::stream::unfold(0u8, |step| async move {
                match step {
                    0 => Some((
                        Ok::<axum::body::Bytes, std::io::Error>(axum::body::Bytes::from(
                            "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
                        )),
                        1,
                    )),
                    1 => {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        Some((
                            Err(std::io::Error::new(std::io::ErrorKind::Other, "boom")),
                            2,
                        ))
                    }
                    _ => None,
                }
            });
            Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from_stream(stream))
                .unwrap()
        }),
    );
    let (base, _mock) = support::spawn_mock(app).await;
    let handle = spawn_proxy(base, UpstreamDialect::OpenAiChat).await;
    let resp = reqwest::Client::new()
        .post(url(&handle, "/v1/messages"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({"model": "m", "max_tokens": 10, "stream": true, "messages": []}))
        .send()
        .await
        .unwrap();
    let text = tokio::time::timeout(Duration::from_secs(3), resp.text())
        .await
        .unwrap()
        .unwrap();
    assert!(text.contains("event: error"), "{text}");
    assert!(!text.contains("message_stop"), "{text}");
    let _ = handle.shutdown.send(());
}

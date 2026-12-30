pub mod log;
pub mod models;
pub mod passthrough;
pub mod server;
pub mod sse;
pub mod translate_anthropic;

pub use sse::{format_sse, format_sse_data, parse_sse_line, SseEvent};
pub use translate_anthropic::{
    anthropic_to_chat_request, chat_chunk_to_anthropic_events,
    chat_response_to_anthropic_message, finish_anthropic_stream, map_stop_reason, StreamState,
};

use serde_json::{json, Value};

/// Inbound dialect for error shaping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Anthropic,
    OpenAiChat,
}

fn error_type(status: u16) -> &'static str {
    match status {
        400 => "invalid_request_error",
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        500..=599 => "api_error",
        _ => "invalid_request_error",
    }
}

/// True when a `sk-`/`hf_` prefix at `start` sits inside a larger word
/// (e.g. `task-driven`). Such hits are not credentials.
fn inside_word(s: &str, start: usize) -> bool {
    match s[..start].chars().next_back() {
        Some(c) => c.is_alphanumeric(),
        None => false,
    }
}

/// Replace credential-looking tokens in a string with `[redacted]`.
pub fn redact(s: &str) -> String {
    // Lowercased copy for case-insensitive prefix matching (ASCII keys/prefixes).
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut cursor = 0usize;
    while cursor < s.len() {
        let mut hit: Option<(usize, usize)> = None; // (start, prefix_len)
        for prefix in ["bearer", "sk-", "hf_", "x-api-key", "x_api_key"] {
            let mut from = cursor;
            while let Some(rel) = lower[from..].find(prefix) {
                let start = from + rel;
                if (prefix == "sk-" || prefix == "hf_") && inside_word(s, start) {
                    from = start + 1;
                    continue;
                }
                if hit.map(|(h, _)| start < h).unwrap_or(true) {
                    hit = Some((start, prefix.len()));
                }
                break;
            }
        }
        let Some((start, plen)) = hit else {
            out.push_str(&s[cursor..]);
            break;
        };
        // For `bearer`, require a separator + token after it.
        let after = &s[start + plen..];
        let trimmed = after.trim_start_matches(|c: char| {
            c == ':' || c == '=' || c.is_whitespace() || c == '"' || c == '\''
        });
        let token_start = start + plen + (after.len() - trimmed.len());
        if prefix_is_bearer(&lower[start..start + plen]) && token_start == start + plen {
            // No separator/token after `bearer`; emit as-is and continue.
            out.push_str(&s[start..start + plen]);
            cursor = start + plen;
            continue;
        }
        let token_len = trimmed
            .find(|c: char| {
                c.is_whitespace()
                    || c == '"'
                    || c == '\''
                    || c == ','
                    || c == '}'
                    || c == ']'
                    || c == ')'
            })
            .unwrap_or(trimmed.len());
        out.push_str(&s[cursor..start]);
        out.push_str("[redacted]");
        cursor = token_start + token_len;
    }
    out
}

fn prefix_is_bearer(p: &str) -> bool {
    p == "bearer"
}

/// Remove any `authorization` / `x-api-key` keys from a cloned JSON value.
fn strip_sensitive_keys(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.remove("authorization");
            map.remove("Authorization");
            map.remove("x-api-key");
            map.remove("X-Api-Key");
            for (_, child) in map.iter_mut() {
                strip_sensitive_keys(child);
            }
        }
        Value::Array(arr) => {
            for child in arr.iter_mut() {
                strip_sensitive_keys(child);
            }
        }
        _ => {}
    }
}

/// Extract the upstream error message without leaking headers or keys.
fn extract_message(status: u16, upstream: &Value) -> String {
    let raw = upstream
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .or_else(|| upstream.get("message").and_then(Value::as_str))
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("upstream error {status}"));
    redact(&raw)
}

/// Render an upstream failure in the inbound dialect's error shape.
pub fn map_error_status(status: u16, upstream: &Value, dialect: Dialect) -> Value {
    let mut cleaned = upstream.clone();
    strip_sensitive_keys(&mut cleaned);
    let message = extract_message(status, &cleaned);
    let etype = error_type(status);

    match dialect {
        Dialect::Anthropic => json!({
            "type": "error",
            "error": {"type": etype, "message": message}
        }),
        Dialect::OpenAiChat => json!({
            "error": {
                "message": message,
                "type": etype,
                "code": status
            }
        }),
    }
}

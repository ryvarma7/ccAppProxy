use crate::error::AppError;
use crate::proxy::sse::format_sse;
use serde_json::{json, Value};
use std::collections::HashMap;

/// Streaming translation state. Task 4 owns one per in-flight upstream stream.
#[derive(Debug, Default)]
pub struct StreamState {
    pub started: bool,
    pub finished: bool,
    pub block_index: i64,
    /// Maps an upstream tool-call index to the content block index we exposed.
    pub active_tool_calls: HashMap<usize, i64>,
    pub usage: Value,
    pub model: String,
    /// Block indices that are currently open (have emitted content_block_start).
    pub open_blocks: Vec<i64>,
    /// Index of the current open text block, if any.
    pub text_block: Option<i64>,
    /// True once any tool_use block has been emitted.
    pub saw_tool_calls: bool,
}

impl StreamState {
    pub fn new(model: impl Into<String>) -> Self {
        StreamState {
            model: model.into(),
            ..Default::default()
        }
    }
}

/// Anthropic `stop_reason` values derived from OpenAI `finish_reason`.
pub fn map_stop_reason(finish_reason: Option<&str>) -> &'static str {
    match finish_reason {
        Some("stop") => "end_turn",
        Some("tool_calls") | Some("function_call") => "tool_use",
        Some("length") => "max_tokens",
        Some("content_filter") => "end_turn",
        _ => "end_turn",
    }
}

/// Map Anthropic `tool_choice` to OpenAI Chat `tool_choice`.
fn map_tool_choice(tc: &Value) -> Option<Value> {
    match tc.get("type").and_then(Value::as_str) {
        Some("auto") => Some(json!("auto")),
        Some("any") => Some(json!("required")),
        Some("none") => Some(json!("none")),
        Some("tool") => tc
            .get("name")
            .and_then(Value::as_str)
            .map(|name| json!({"type": "function", "function": {"name": name}})),
        _ => None,
    }
}

/// Extract the plain text of an Anthropic `system` field (string or array of
/// `{"type":"text","text":...}` blocks).
fn extract_system(system: &Value) -> Option<String> {
    match system {
        Value::String(s) => Some(s.clone()),
        Value::Array(blocks) => {
            let mut parts = Vec::new();
            for block in blocks {
                if block.get("type").and_then(Value::as_str) == Some("text") {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        parts.push(text.to_string());
                    }
                }
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n"))
            }
        }
        _ => None,
    }
}

/// Text of an Anthropic content value or tool_result content (string or array
/// of blocks; non-text blocks are JSON-stringified).
fn content_to_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => {
            let mut parts = Vec::new();
            for block in blocks {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(text) = block.get("text").and_then(Value::as_str) {
                            parts.push(text.to_string());
                        }
                    }
                    Some("image") => {
                        if let Some(url) = image_block_to_url(block) {
                            parts.push(json!({"type": "image_url", "image_url": {"url": url}}).to_string());
                        }
                    }
                    _ => parts.push(block.to_string()),
                }
            }
            parts.join("\n")
        }
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Convert an Anthropic `image` block to a data URL.
fn image_block_to_url(block: &Value) -> Option<String> {
    let source = block.get("source")?;
    match source.get("type").and_then(Value::as_str) {
        Some("base64") => {
            let media_type = source.get("media_type").and_then(Value::as_str).unwrap_or("image/png");
            let data = source.get("data").and_then(Value::as_str)?;
            Some(format!("data:{media_type};base64,{data}"))
        }
        Some("url") => source.get("url").and_then(Value::as_str).map(|s| s.to_string()),
        _ => None,
    }
}

/// Convert an Anthropic Messages request into an OpenAI Chat Completions request.
pub fn anthropic_to_chat_request(
    req: &Value,
    target_model: &str,
) -> Result<Value, AppError> {
    let mut out = serde_json::Map::new();
    out.insert("model".to_string(), json!(target_model));
    let max_tokens = req
        .get("max_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(8192);
    out.insert("max_tokens".to_string(), json!(max_tokens));
    let stream = req.get("stream").and_then(Value::as_bool).unwrap_or(false);
    out.insert("stream".to_string(), json!(stream));

    if let Some(t) = req.get("temperature") {
        out.insert("temperature".to_string(), t.clone());
    }
    if let Some(p) = req.get("top_p") {
        out.insert("top_p".to_string(), p.clone());
    }

    if let Some(tools) = req.get("tools").and_then(Value::as_array) {
        let converted: Vec<Value> = tools
            .iter()
            .filter_map(|tool| {
                let name = tool.get("name").and_then(Value::as_str)?;
                let mut function = serde_json::Map::new();
                function.insert("name".to_string(), json!(name));
                if let Some(desc) = tool.get("description") {
                    function.insert("description".to_string(), desc.clone());
                }
                let params = tool
                    .get("input_schema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                function.insert("parameters".to_string(), params);
                Some(json!({"type": "function", "function": Value::Object(function)}))
            })
            .collect();
        if !converted.is_empty() {
            out.insert("tools".to_string(), Value::Array(converted));
        }
    }

    if let Some(tc) = req.get("tool_choice").and_then(|tc| map_tool_choice(tc)) {
        out.insert("tool_choice".to_string(), tc);
    }

    if let Some(stop) = req.get("stop_sequences").and_then(Value::as_array) {
        if !stop.is_empty() {
            out.insert("stop".to_string(), Value::Array(stop.clone()));
        }
    }

    let mut messages: Vec<Value> = Vec::new();

    // System prompt becomes a leading system message.
    if let Some(system) = req.get("system") {
        if let Some(text) = extract_system(system) {
            messages.push(json!({"role": "system", "content": text}));
        }
    }

    if let Some(msgs) = req.get("messages").and_then(Value::as_array) {
        for msg in msgs {
            let role = msg.get("role").and_then(Value::as_str).unwrap_or("user");
            let content = msg.get("content");
            match content {
                Some(Value::String(s)) => {
                    messages.push(json!({"role": role, "content": s}));
                }
                Some(Value::Array(blocks)) => match role {
                    "assistant" => {
                        let mut text_parts: Vec<String> = Vec::new();
                        let mut tool_calls: Vec<Value> = Vec::new();
                        let mut image_parts: Vec<Value> = Vec::new();
                        for block in blocks {
                            match block.get("type").and_then(Value::as_str) {
                                Some("text") => {
                                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                                        text_parts.push(text.to_string());
                                    }
                                }
                                Some("tool_use") => {
                                    let id = block
                                        .get("id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("toolu_proxy");
                                    let name = block
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or("");
                                    let input = parse_arguments(block.get("input"));
                                    let arguments = serde_json::to_string(&input)
                                        .unwrap_or_else(|_| "{}".to_string());
                                    tool_calls.push(json!({
                                        "id": id,
                                        "type": "function",
                                        "function": {"name": name, "arguments": arguments}
                                    }));
                                }
                                Some("image") => {
                                    if let Some(url) = image_block_to_url(block) {
                                        image_parts.push(json!({
                                            "type": "image_url",
                                            "image_url": {"url": url}
                                        }));
                                    }
                                }
                                _ => {}
                            }
                        }
                        let mut map = serde_json::Map::new();
                        map.insert("role".to_string(), json!("assistant"));
                        let joined = text_parts.join("\n");
                        if image_parts.is_empty() {
                            if joined.is_empty() && !tool_calls.is_empty() {
                                map.insert("content".to_string(), Value::Null);
                            } else if joined.is_empty() {
                                map.insert("content".to_string(), json!(""));
                            } else {
                                map.insert("content".to_string(), json!(joined));
                            }
                        } else {
                            let mut parts: Vec<Value> = Vec::new();
                            if !joined.is_empty() {
                                parts.push(json!({"type": "text", "text": joined}));
                            }
                            parts.extend(image_parts);
                            map.insert("content".to_string(), Value::Array(parts));
                        }
                        if !tool_calls.is_empty() {
                            map.insert("tool_calls".to_string(), Value::Array(tool_calls));
                        }
                        messages.push(Value::Object(map));
                    }
                    _ => {
                        // User message: may contain text, image, and tool_result blocks.
                        // Chat requires tool messages directly after the assistant
                        // tool_calls, so emit every tool_result first, then any
                        // remaining user text/image parts.
                        let mut pending_parts: Vec<Value> = Vec::new();
                        let mut tool_messages: Vec<Value> = Vec::new();
                        for block in blocks {
                            match block.get("type").and_then(Value::as_str) {
                                Some("text") => {
                                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                                        pending_parts.push(json!({"type": "text", "text": text}));
                                    }
                                }
                                Some("image") => {
                                    if let Some(url) = image_block_to_url(block) {
                                        pending_parts.push(json!({
                                            "type": "image_url",
                                            "image_url": {"url": url}
                                        }));
                                    }
                                }
                                Some("tool_result") => {
                                    let tool_use_id = block
                                        .get("tool_use_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("");
                                    let content = block
                                        .get("content")
                                        .map(content_to_text)
                                        .unwrap_or_default();
                                    tool_messages.push(json!({
                                        "role": "tool",
                                        "tool_call_id": tool_use_id,
                                        "content": content
                                    }));
                                }
                                _ => {}
                            }
                        }
                        messages.extend(tool_messages);
                        if !pending_parts.is_empty() {
                            let has_image = pending_parts
                                .iter()
                                .any(|p| p.get("type").and_then(Value::as_str) == Some("image_url"));
                            if has_image {
                                messages.push(json!({
                                    "role": "user",
                                    "content": Value::Array(pending_parts)
                                }));
                            } else {
                                let text = pending_parts
                                    .iter()
                                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                if !text.is_empty() {
                                    messages.push(json!({"role": "user", "content": text}));
                                }
                            }
                        }
                    }
                },
                Some(Value::Null) | None => {
                    messages.push(json!({"role": role, "content": ""}));
                }
                Some(other) => {
                    messages.push(json!({"role": role, "content": other}));
                }
            }
        }
    }

    out.insert("messages".to_string(), Value::Array(messages));
    Ok(Value::Object(out))
}

fn frame(event: &str, data: Value) -> String {
    let text = serde_json::to_string(&data).unwrap_or_else(|_| "{}".to_string());
    String::from_utf8_lossy(&format_sse(event, &text)).to_string()
}

fn usage_output_tokens(chunk: &Value) -> u64 {
    chunk
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn update_usage(state: &mut StreamState, chunk: &Value) {
    if let Some(usage) = chunk.get("usage") {
        if let Some(obj) = usage.as_object() {
            if !obj.is_empty() {
                state.usage = usage.clone();
            }
        }
    }
}

fn open_block(state: &mut StreamState, index: i64) {
    if !state.open_blocks.contains(&index) {
        state.open_blocks.push(index);
    }
}

/// Close the currently open text block, if any. Tool blocks stay open so
/// parallel tool calls can stream concurrently.
fn close_text_block(state: &mut StreamState, out: &mut Vec<String>) {
    if let Some(index) = state.text_block.take() {
        out.push(frame(
            "content_block_stop",
            json!({"type": "content_block_stop", "index": index}),
        ));
        state.open_blocks.retain(|&i| i != index);
    }
}

/// Close all currently open content blocks in descending order and emit
/// `content_block_stop` frames for them.
fn close_all_blocks(state: &mut StreamState, out: &mut Vec<String>) {
    let mut open = state.open_blocks.clone();
    open.sort_unstable();
    for idx in open.into_iter().rev() {
        out.push(frame(
            "content_block_stop",
            json!({"type": "content_block_stop", "index": idx}),
        ));
    }
    state.open_blocks.clear();
    state.active_tool_calls.clear();
    state.text_block = None;
}

/// Translate one OpenAI Chat Completions streaming chunk into zero or more
/// complete Anthropic SSE frames.
pub fn chat_chunk_to_anthropic_events(chunk: &Value, state: &mut StreamState) -> Vec<String> {
    let mut out = Vec::new();
    update_usage(state, chunk);

    // Ignore any deltas that arrive after the stream reached a terminal state.
    if state.finished {
        return out;
    }
    let choices = chunk.get("choices").and_then(Value::as_array);
    if choices.is_none() || choices.map(|c| c.is_empty()).unwrap_or(true) {
        return out;
    }
    let choice = &choices.unwrap()[0];

    if !state.started {
        state.started = true;
        out.push(frame(
            "message_start",
            json!({
                "type": "message_start",
                "message": {
                    "id": "msg_proxy",
                    "type": "message",
                    "role": "assistant",
                    "model": state.model,
                    "content": [],
                    "stop_reason": null,
                    "stop_sequence": null,
                    "usage": {"input_tokens": 0, "output_tokens": 0}
                }
            }),
        ));
    }

    let delta = choice.get("delta").cloned().unwrap_or_else(|| json!({}));

    // Text content (and reasoning_content, treated as plain text).
    let text = delta
        .get("content")
        .and_then(Value::as_str)
        .or_else(|| delta.get("reasoning_content").and_then(Value::as_str));
    if let Some(text) = text {
        if !text.is_empty() {
            if let Some(index) = state.text_block {
                out.push(frame(
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": index,
                        "delta": {"type": "text_delta", "text": text}
                    }),
                ));
            } else {
                // Close any open block (e.g. a tool block) before opening a text block.
                close_all_blocks(state, &mut out);
                let index = state.block_index;
                state.block_index += 1;
                state.text_block = Some(index);
                open_block(state, index);
                out.push(frame(
                    "content_block_start",
                    json!({
                        "type": "content_block_start",
                        "index": index,
                        "content_block": {"type": "text", "text": ""}
                    }),
                ));
                out.push(frame(
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": index,
                        "delta": {"type": "text_delta", "text": text}
                    }),
                ));
            }
        }
    }

    // Tool call deltas.
    if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
        for tc in tool_calls {
            let tc_index = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            let function = tc.get("function").cloned().unwrap_or_else(|| json!({}));
            let arguments = function
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();

            if let Some(&block_idx) = state.active_tool_calls.get(&tc_index) {
                out.push(frame(
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": block_idx,
                        "delta": {"type": "input_json_delta", "partial_json": arguments}
                    }),
                ));
            } else {
                // Close an open text block before opening the tool block. Other
                // tool blocks stay open: parallel tool calls stream together.
                close_text_block(state, &mut out);
                let block_idx = state.block_index;
                state.block_index += 1;
                state.active_tool_calls.insert(tc_index, block_idx);
                state.text_block = None;
                state.saw_tool_calls = true;
                open_block(state, block_idx);
                let id = tc
                    .get("id")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("toolu_proxy_{block_idx}"));
                let name = function
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                out.push(frame(
                    "content_block_start",
                    json!({
                        "type": "content_block_start",
                        "index": block_idx,
                        "content_block": {
                            "type": "tool_use",
                            "id": id,
                            "name": name,
                            "input": {}
                        }
                    }),
                ));
                out.push(frame(
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": block_idx,
                        "delta": {"type": "input_json_delta", "partial_json": arguments}
                    }),
                ));
            }
        }
    }

    if let Some(fr) = choice.get("finish_reason").and_then(Value::as_str) {
        if !state.finished {
            state.finished = true;
            let mut open = state.open_blocks.clone();
            open.sort_unstable();
            for idx in open.into_iter().rev() {
                out.push(frame(
                    "content_block_stop",
                    json!({"type": "content_block_stop", "index": idx}),
                ));
            }
            state.open_blocks.clear();
            state.active_tool_calls.clear();
            state.text_block = None;
            let stop_reason = if fr == "stop" && state.saw_tool_calls {
                "tool_use"
            } else {
                map_stop_reason(Some(fr))
            };
            out.push(frame(
                "message_delta",
                json!({
                    "type": "message_delta",
                    "delta": {"stop_reason": stop_reason, "stop_sequence": null},
                    "usage": {"output_tokens": usage_output_tokens(chunk)}
                }),
            ));
            out.push(frame("message_stop", json!({"type": "message_stop"})));
        }
    }

    out
}

/// Emit the closing Anthropic frames when the upstream stream ended without a
/// `finish_reason`. Idempotent: emits nothing when already finished/started.
pub fn finish_anthropic_stream(state: &mut StreamState) -> Vec<String> {
    let mut out = Vec::new();
    if state.finished {
        return out;
    }
    if !state.started {
        state.started = true;
        out.push(frame(
            "message_start",
            json!({
                "type": "message_start",
                "message": {
                    "id": "msg_proxy",
                    "type": "message",
                    "role": "assistant",
                    "model": state.model,
                    "content": [],
                    "stop_reason": null,
                    "stop_sequence": null,
                    "usage": {"input_tokens": 0, "output_tokens": 0}
                }
            }),
        ));
    }
    state.finished = true;
    let had_tool_calls = state.saw_tool_calls;
    let mut open = state.open_blocks.clone();
    open.sort_unstable();
    for idx in open.into_iter().rev() {
        out.push(frame(
            "content_block_stop",
            json!({"type": "content_block_stop", "index": idx}),
        ));
    }
    state.open_blocks.clear();
    state.active_tool_calls.clear();
    state.text_block = None;
    out.push(frame(
        "message_delta",
        json!({
            "type": "message_delta",
            "delta": {
                "stop_reason": if had_tool_calls { "tool_use" } else { "end_turn" },
                "stop_sequence": null
            },
            "usage": {"output_tokens": usage_output_tokens_from_state(state)}
        }),
    ));
    out.push(frame("message_stop", json!({"type": "message_stop"})));
    out
}

fn usage_output_tokens_from_state(state: &StreamState) -> u64 {
    state
        .usage
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// Parse a tool-call arguments string into JSON, falling back to `{}`.
pub fn parse_arguments(args: Option<&Value>) -> Value {
    match args {
        Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
            Ok(v) if v.is_object() => v,
            _ => json!({}),
        },
        Some(Value::Object(o)) => Value::Object(o.clone()),
        _ => json!({}),
    }
}

/// Non-streaming OpenAI Chat Completions response → Anthropic message.
pub fn chat_response_to_anthropic_message(resp: &Value, model: &str) -> Value {
    let choice = resp
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let message = choice.get("message").cloned().unwrap_or_else(|| json!({}));

    let mut content: Vec<Value> = Vec::new();
    if let Some(text) = message.get("content").and_then(Value::as_str) {
        if !text.is_empty() {
            content.push(json!({"type": "text", "text": text}));
        }
    }
    if let Some(tool_calls) = message.get("tool_calls").and_then(Value::as_array) {
        for tc in tool_calls {
            let id = tc.get("id").and_then(Value::as_str).unwrap_or("toolu_proxy");
            let function = tc.get("function").cloned().unwrap_or_else(|| json!({}));
            let name = function.get("name").and_then(Value::as_str).unwrap_or("");
            let input = parse_arguments(function.get("arguments"));
            content.push(json!({
                "type": "tool_use",
                "id": id,
                "name": name,
                "input": input
            }));
        }
    }

    let finish_reason = choice.get("finish_reason").and_then(Value::as_str);
    let stop_reason = if finish_reason == Some("stop") && !content.iter().any(|c| c["type"] == "tool_use") {
        map_stop_reason(finish_reason)
    } else if content.iter().any(|c| c["type"] == "tool_use") && finish_reason == Some("stop") {
        "tool_use"
    } else {
        map_stop_reason(finish_reason)
    };
    let usage = resp.get("usage").cloned().unwrap_or_else(|| json!({}));
    let input_tokens = usage.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0);
    let output_tokens = usage
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    json!({
        "id": resp.get("id").and_then(Value::as_str).unwrap_or("msg_proxy"),
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content,
        "stop_reason": stop_reason,
        "stop_sequence": null,
        "usage": {"input_tokens": input_tokens, "output_tokens": output_tokens}
    })
}

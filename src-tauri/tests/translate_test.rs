use ccappproxy_lib::proxy::translate_anthropic::{
    anthropic_to_chat_request, chat_chunk_to_anthropic_events, chat_response_to_anthropic_message,
    finish_anthropic_stream, map_stop_reason, StreamState,
};
use ccappproxy_lib::proxy::{map_error_status, Dialect};
use serde_json::{json, Value};

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), name);
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    serde_json::from_str(&raw).unwrap()
}

/// Parse complete SSE frames produced by the translator into (event, data) pairs.
fn frames_to_pairs(frames: &[String]) -> Vec<(String, Value)> {
    frames
        .iter()
        .map(|frame| {
            let mut event = String::new();
            let mut data = String::new();
            for line in frame.lines() {
                if let Some(rest) = line.strip_prefix("event: ") {
                    event = rest.to_string();
                } else if let Some(rest) = line.strip_prefix("data: ") {
                    data = rest.to_string();
                }
            }
            let parsed: Value = serde_json::from_str(&data)
                .unwrap_or_else(|e| panic!("bad json in frame {frame:?}: {e}"));
            (event, parsed)
        })
        .collect()
}

#[test]
fn anthropic_request_to_chat_shape() {
    let req = fixture("anthropic_req_system_tools.json");
    let out = anthropic_to_chat_request(&req, "target-model").unwrap();

    assert_eq!(out["model"], "target-model");
    assert_eq!(out["max_tokens"], 1024);
    assert_eq!(out["stream"], true);
    assert_eq!(out["temperature"], 0.2);
    assert_eq!(out["top_p"], 0.9);
    // Anthropic-only fields dropped
    assert!(out.get("thinking").is_none());
    assert!(out.get("metadata").is_none());
    assert!(out.get("top_k").is_none());

    let msgs = out["messages"].as_array().unwrap();
    assert_eq!(msgs[0]["role"], "system");
    assert_eq!(msgs[0]["content"], "You are a helpful assistant.");

    // assistant message carries tool_calls with function name
    let assistant = msgs
        .iter()
        .find(|m| m["role"] == "assistant")
        .expect("assistant message");
    let tool_calls = assistant["tool_calls"].as_array().expect("tool_calls");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0]["id"], "toolu_01");
    assert_eq!(tool_calls[0]["type"], "function");
    assert_eq!(tool_calls[0]["function"]["name"], "get_weather");
    let args: Value =
        serde_json::from_str(tool_calls[0]["function"]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(args, json!({"city": "Paris", "units": "c"}));

    // tool role message with tool_call_id
    let tool_msg = msgs
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("tool message");
    assert_eq!(tool_msg["tool_call_id"], "toolu_01");
    assert_eq!(tool_msg["content"], "Sunny, 21C");

    // tools converted
    let tools = out["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["type"], "function");
    assert_eq!(tools[0]["function"]["name"], "get_weather");
    assert_eq!(tools[0]["function"]["parameters"]["required"][0], "city");

    // tool_choice auto
    assert_eq!(out["tool_choice"], "auto");
}

#[test]
fn map_stop_reason_rules() {
    assert_eq!(map_stop_reason(Some("stop")), "end_turn");
    assert_eq!(map_stop_reason(Some("tool_calls")), "tool_use");
    assert_eq!(map_stop_reason(Some("length")), "max_tokens");
    assert_eq!(map_stop_reason(Some("content_filter")), "end_turn");
    assert_eq!(map_stop_reason(None), "end_turn");
    assert_eq!(map_stop_reason(Some("weird")), "end_turn");
}

#[test]
fn chat_stream_chunks_to_anthropic_events() {
    let chunks = fixture("chat_stream_chunks.json");
    let mut state = StreamState {
        model: "claude-sonnet-4-5".to_string(),
        ..Default::default()
    };
    let mut frames = Vec::new();
    for chunk in chunks.as_array().unwrap() {
        frames.extend(chat_chunk_to_anthropic_events(chunk, &mut state));
    }
    let pairs = frames_to_pairs(&frames);
    let types: Vec<String> = pairs.iter().map(|(ev, _)| ev.clone()).collect();

    // message_start first
    assert_eq!(types[0], "message_start");
    assert_eq!(pairs[0].1["message"]["model"], "claude-sonnet-4-5");
    assert_eq!(pairs[0].1["message"]["role"], "assistant");

    // text delta present
    let text_delta = pairs
        .iter()
        .find(|(ev, d)| ev == "content_block_delta" && d["delta"]["type"] == "text_delta")
        .expect("text_delta event");
    assert_eq!(text_delta.1["delta"]["text"], "Hello");

    // tool_use block start present
    let tool_start = pairs
        .iter()
        .find(|(ev, d)| {
            ev == "content_block_start" && d["content_block"]["type"] == "tool_use"
        })
        .expect("tool_use content_block_start");
    assert_eq!(tool_start.1["content_block"]["id"], "call_abc");
    assert_eq!(tool_start.1["content_block"]["name"], "get_weather");

    // input_json_delta events present (two fragments)
    let input_deltas: Vec<&Value> = pairs
        .iter()
        .filter(|(ev, d)| {
            ev == "content_block_delta" && d["delta"]["type"] == "input_json_delta"
        })
        .map(|(_, d)| d)
        .collect();
    assert_eq!(input_deltas.len(), 2);
    assert_eq!(input_deltas[0]["delta"]["partial_json"], "{\"city\":");
    assert_eq!(input_deltas[1]["delta"]["partial_json"], "\"Paris\"}");

    // message_delta carries tool_use stop reason and usage
    let msg_delta = pairs
        .iter()
        .find(|(ev, _)| ev == "message_delta")
        .expect("message_delta");
    assert_eq!(msg_delta.1["delta"]["stop_reason"], "tool_use");
    assert_eq!(msg_delta.1["usage"]["output_tokens"], 7);

    // message_stop last
    assert_eq!(types.last().unwrap(), "message_stop");

    // ordering checks (subsequence)
    let pos = |pred: &dyn Fn(&(String, Value)) -> bool| -> usize {
        pairs
            .iter()
            .position(|p| pred(p))
            .unwrap_or_else(|| panic!("event not found; sequence={types:?}"))
    };
    let p_msg_start = pos(&|p| p.0 == "message_start");
    let p_text_start = pos(&|p| {
        p.0 == "content_block_start" && p.1["content_block"]["type"] == "text"
    });
    let p_text_delta = pos(&|p| p.0 == "content_block_delta" && p.1["delta"]["type"] == "text_delta");
    let p_tool_start = pos(&|p| {
        p.0 == "content_block_start" && p.1["content_block"]["type"] == "tool_use"
    });
    let p_input_delta = pos(&|p| {
        p.0 == "content_block_delta" && p.1["delta"]["type"] == "input_json_delta"
    });
    let p_msg_delta = pos(&|p| p.0 == "message_delta");
    let p_msg_stop = pos(&|p| p.0 == "message_stop");
    assert!(p_msg_start < p_text_start);
    assert!(p_text_start < p_text_delta);
    assert!(p_text_delta < p_tool_start);
    assert!(p_tool_start < p_input_delta);
    assert!(p_input_delta < p_msg_delta);
    assert!(p_msg_delta < p_msg_stop);

    // all open content blocks are stopped before message_delta
    let stop_count = pairs
        .iter()
        .filter(|(ev, _)| ev == "content_block_stop")
        .count();
    assert_eq!(stop_count, 2);
    let p_last_stop = pos(&|p| p.0 == "content_block_stop");
    assert!(p_last_stop < p_msg_delta);
}

#[test]
fn chat_stream_null_args_no_panic() {
    let chunk = fixture("chat_stream_null_args.json");
    let mut state = StreamState {
        model: "m".to_string(),
        ..Default::default()
    };
    let frames = chat_chunk_to_anthropic_events(&chunk, &mut state);
    let pairs = frames_to_pairs(&frames);
    let input_delta = pairs
        .iter()
        .find(|(ev, d)| {
            ev == "content_block_delta" && d["delta"]["type"] == "input_json_delta"
        })
        .expect("input_json_delta");
    assert_eq!(input_delta.1["delta"]["partial_json"], "");
}

#[test]
fn chat_response_to_anthropic_message_shapes() {
    let resp = fixture("chat_resp_simple.json");
    let out = chat_response_to_anthropic_message(&resp, "claude-sonnet-4-5");
    assert_eq!(out["type"], "message");
    assert_eq!(out["role"], "assistant");
    assert_eq!(out["model"], "claude-sonnet-4-5");
    assert_eq!(out["content"][0]["type"], "text");
    assert_eq!(out["content"][0]["text"], "Hi there!");
    assert_eq!(out["stop_reason"], "end_turn");
    assert_eq!(out["usage"]["input_tokens"], 5);
    assert_eq!(out["usage"]["output_tokens"], 2);

    // tool call variant with invalid/empty arguments falls back to {}
    let resp_tool = json!({
        "id": "x",
        "choices": [{
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": { "name": "do_it", "arguments": "" }
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": { "prompt_tokens": 1, "completion_tokens": 2 }
    });
    let out_tool = chat_response_to_anthropic_message(&resp_tool, "m");
    assert_eq!(out_tool["stop_reason"], "tool_use");
    let tu = out_tool["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "tool_use")
        .expect("tool_use content");
    assert_eq!(tu["id"], "call_1");
    assert_eq!(tu["name"], "do_it");
    assert_eq!(tu["input"], json!({}));
}

#[test]
fn map_error_status_redacts_secrets() {
    let err = map_error_status(
        429,
        &json!({"error": {"message": "rate limit Bearer sk-secret123"}}),
        Dialect::Anthropic,
    );
    assert_eq!(err["type"], "error");
    assert_eq!(err["error"]["type"], "rate_limit_error");
    let serialized = serde_json::to_string(&err).unwrap();
    assert!(!serialized.contains("sk-secret123"));
    assert!(!serialized.contains("Bearer"));
    assert!(err["error"]["message"]
        .as_str()
        .unwrap()
        .contains("rate limit"));

    // openai dialect shape
    let oai = map_error_status(
        401,
        &json!({"message": "bad key sk-abcdef"}),
        Dialect::OpenAiChat,
    );
    assert_eq!(oai["error"]["type"], "authentication_error");
    assert_eq!(oai["error"]["code"], 401);
    assert!(!serde_json::to_string(&oai).unwrap().contains("sk-abcdef"));

    // unknown status falls back to api_error for 5xx and invalid_request_error otherwise
    let e502 = map_error_status(502, &json!({}), Dialect::Anthropic);
    assert_eq!(e502["error"]["type"], "api_error");
    assert!(e502["error"]["message"]
        .as_str()
        .unwrap()
        .contains("502"));
    let e418 = map_error_status(418, &json!({}), Dialect::Anthropic);
    assert_eq!(e418["error"]["type"], "invalid_request_error");
    let oai_resp = map_error_status(503, &json!({}), Dialect::OpenAiChat);
    assert_eq!(oai_resp["error"]["code"], 503);
}

#[test]
fn finish_anthropic_stream_emits_tail_once() {
    let mut state = StreamState {
        model: "m".to_string(),
        ..Default::default()
    };
    // partial chunk: started and text block open, no finish_reason
    let chunk = json!({
        "choices": [{ "index": 0, "delta": { "content": "partial" }, "finish_reason": null }]
    });
    let first = chat_chunk_to_anthropic_events(&chunk, &mut state);
    assert!(!first.is_empty());

    let tail = finish_anthropic_stream(&mut state);
    let pairs = frames_to_pairs(&tail);
    let types: Vec<String> = pairs.iter().map(|(ev, _)| ev.clone()).collect();
    assert!(types.contains(&"content_block_stop".to_string()));
    assert!(types.contains(&"message_delta".to_string()));
    assert_eq!(types.last().unwrap(), "message_stop");

    // calling twice emits nothing
    let again = finish_anthropic_stream(&mut state);
    assert!(again.is_empty());
}

#[test]
fn redact_covers_header_and_json_secret_forms() {
    use ccappproxy_lib::proxy::redact;
    assert_eq!(redact("x-api-key: abc123"), "[redacted]");
    assert_eq!(redact("\"x-api-key\":\"abc123\""), "\"[redacted]\"");
    assert_eq!(redact("x-api-key = abc123"), "[redacted]");
    assert_eq!(redact("bearer tokenvalue"), "[redacted]");
    assert_eq!(redact("Bearer tokenvalue"), "[redacted]");
    assert_eq!(redact("key sk-abc123 end"), "key [redacted] end");
    assert_eq!(redact("key hf_abc end"), "key [redacted] end");
    assert_eq!(redact("no secret here"), "no secret here");
}

#[test]
fn null_and_string_tool_use_input_coerced_to_object() {
    let req = json!({
        "model": "claude",
        "max_tokens": 100,
        "messages": [
            { "role": "assistant", "content": [
                { "type": "tool_use", "id": "t1", "name": "f1", "input": null },
                { "type": "tool_use", "id": "t2", "name": "f2", "input": "not an object" }
            ]}
        ]
    });
    let chat = anthropic_to_chat_request(&req, "target").unwrap();
    let calls = chat["messages"][0]["tool_calls"].as_array().unwrap();
    let a1: Value = serde_json::from_str(calls[0]["function"]["arguments"].as_str().unwrap()).unwrap();
    let a2: Value = serde_json::from_str(calls[1]["function"]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(a1, json!({}));
    assert_eq!(a2, json!({}));
}

#[test]
fn text_tool_text_opens_new_text_block_after_tool() {
    let mut state = StreamState {
        model: "m".to_string(),
        ..Default::default()
    };
    let chunks = [
        json!({ "choices": [{ "index": 0, "delta": { "content": "one" }, "finish_reason": null }] }),
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{
            "index": 0, "id": "c1", "type": "function",
            "function": { "name": "f", "arguments": "{}" }
        }] }, "finish_reason": null }] }),
        json!({ "choices": [{ "index": 0, "delta": { "content": "two" }, "finish_reason": null }] }),
    ];
    let mut frames = Vec::new();
    for c in &chunks {
        frames.extend(chat_chunk_to_anthropic_events(c, &mut state));
    }
    let pairs = frames_to_pairs(&frames);
    let text_blocks: Vec<&Value> = pairs
        .iter()
        .filter(|(ev, d)| ev == "content_block_start" && d["content_block"]["type"] == "text")
        .map(|(_, d)| d)
        .collect();
    assert_eq!(text_blocks.len(), 2);
    assert_eq!(text_blocks[0]["index"], 0);
    assert_eq!(text_blocks[1]["index"], 2);
    let deltas: Vec<&Value> = pairs
        .iter()
        .filter(|(ev, d)| ev == "content_block_delta" && d["delta"]["type"] == "text_delta")
        .map(|(_, d)| d)
        .collect();
    assert_eq!(deltas.len(), 2);
    assert_eq!(deltas[0]["index"], 0);
    assert_eq!(deltas[1]["index"], 2);
}

#[test]
fn finish_anthropic_stream_before_start() {
    let mut state = StreamState {
        model: "m".to_string(),
        ..Default::default()
    };
    let frames = finish_anthropic_stream(&mut state);
    let pairs = frames_to_pairs(&frames);
    let types: Vec<String> = pairs.iter().map(|(ev, _)| ev.clone()).collect();
    assert_eq!(types.first().unwrap(), "message_start");
    assert_eq!(types.last().unwrap(), "message_stop");
    assert!(finish_anthropic_stream(&mut state).is_empty());
}

#[test]
fn text_after_tool_call_opens_new_block_with_next_index() {
    let mut state = StreamState {
        model: "m".to_string(),
        ..Default::default()
    };
    let tool_chunk = json!({
        "choices": [{ "index": 0, "delta": {
            "tool_calls": [{
                "index": 0, "id": "c1", "type": "function",
                "function": { "name": "f", "arguments": "{}" }
            }]
        }, "finish_reason": null }]
    });
    let text_chunk = json!({
        "choices": [{ "index": 0, "delta": { "content": "after" }, "finish_reason": null }]
    });
    let mut frames = chat_chunk_to_anthropic_events(&tool_chunk, &mut state);
    frames.extend(chat_chunk_to_anthropic_events(&text_chunk, &mut state));
    let pairs = frames_to_pairs(&frames);

    let text_start = pairs
        .iter()
        .find(|(ev, d)| {
            ev == "content_block_start" && d["content_block"]["type"] == "text"
        })
        .expect("text content_block_start after tool call");
    assert_eq!(text_start.1["index"], 1);

    let text_delta = pairs
        .iter()
        .find(|(ev, d)| {
            ev == "content_block_delta" && d["delta"]["type"] == "text_delta"
        })
        .expect("text_delta");
    assert_eq!(text_delta.1["index"], 1);
    assert_eq!(text_delta.1["delta"]["text"], "after");
}

#[test]
fn redact_respects_token_boundaries() {
    use ccappproxy_lib::proxy::redact;
    assert_eq!(redact("task-driven workflow"), "task-driven workflow");
    assert_eq!(redact("a task-driven run"), "a task-driven run");
    assert_eq!(redact("sk-abc"), "[redacted]");
    assert_eq!(redact("hf_abc"), "[redacted]");
    assert_eq!(redact("Bearer sk-abc"), "[redacted]");
    assert_eq!(redact("(sk-abc)"), "([redacted])");
}

#[test]
fn anthropic_events_ignored_after_finish() {
    let mut state = StreamState {
        model: "m".to_string(),
        ..Default::default()
    };
    let done = json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }] });
    let first = chat_chunk_to_anthropic_events(&done, &mut state);
    assert!(first.iter().any(|f| f.contains("message_stop")));
    let late = json!({ "choices": [{ "index": 0, "delta": { "content": "late" }, "finish_reason": null }] });
    assert!(chat_chunk_to_anthropic_events(&late, &mut state).is_empty());
}

#[test]
fn content_block_stop_emitted_before_next_block() {
    let mut state = StreamState {
        model: "m".to_string(),
        ..Default::default()
    };
    let chunks = [
        json!({ "choices": [{ "index": 0, "delta": { "content": "one" }, "finish_reason": null }] }),
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{
            "index": 0, "id": "c1", "type": "function",
            "function": { "name": "f", "arguments": "{}" }
        }] }, "finish_reason": null }] }),
    ];
    let mut frames = Vec::new();
    for c in &chunks {
        frames.extend(chat_chunk_to_anthropic_events(c, &mut state));
    }
    let pairs = frames_to_pairs(&frames);
    let types: Vec<&str> = pairs.iter().map(|(e, _)| e.as_str()).collect();
    let text_start = types.iter().position(|t| *t == "content_block_start").unwrap();
    let stop = types.iter().position(|t| *t == "content_block_stop").unwrap();
    let tool_start = types
        .iter()
        .enumerate()
        .position(|(i, _)| pairs[i].0 == "content_block_start" && pairs[i].1["content_block"]["type"] == "tool_use")
        .unwrap();
    assert!(text_start < stop && stop < tool_start, "{types:?}");
    assert_eq!(pairs[stop].1["index"], 0);
}


#[test]
fn parallel_tool_calls_keep_blocks_open() {
    let mut state = StreamState {
        model: "m".to_string(),
        ..Default::default()
    };
    let chunks = [
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{
            "index": 0, "id": "c1", "type": "function",
            "function": { "name": "f1", "arguments": "{\"a\":" }
        }] }, "finish_reason": null }] }),
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{
            "index": 1, "id": "c2", "type": "function",
            "function": { "name": "f2", "arguments": "{\"b\":" }
        }] }, "finish_reason": null }] }),
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{
            "index": 0, "function": { "arguments": "1}" }
        }] }, "finish_reason": null }] }),
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{
            "index": 1, "function": { "arguments": "2}" }
        }] }, "finish_reason": "tool_calls" }] }),
    ];
    let mut frames = Vec::new();
    for c in &chunks {
        frames.extend(chat_chunk_to_anthropic_events(c, &mut state));
    }
    let pairs = frames_to_pairs(&frames);
    let starts: Vec<&Value> = pairs
        .iter()
        .filter(|(ev, d)| ev == "content_block_start" && d["content_block"]["type"] == "tool_use")
        .map(|(_, d)| d)
        .collect();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[0]["index"], 0);
    assert_eq!(starts[1]["index"], 1);
    // First tool block must not be stopped before the second starts.
    let first_stop = pairs.iter().position(|(ev, _)| ev == "content_block_stop").unwrap();
    let second_start = pairs
        .iter()
        .position(|(ev, d)| ev == "content_block_start" && d["content_block"]["name"] == "f2")
        .unwrap();
    assert!(second_start < first_stop, "tool block closed early");
    let args0: String = pairs
        .iter()
        .filter(|(ev, d)| {
            ev == "content_block_delta" && d["index"] == 0 && d["delta"]["type"] == "input_json_delta"
        })
        .filter_map(|(_, d)| d["delta"]["partial_json"].as_str().map(|s| s.to_string()))
        .collect();
    let args1: String = pairs
        .iter()
        .filter(|(ev, d)| {
            ev == "content_block_delta" && d["index"] == 1 && d["delta"]["type"] == "input_json_delta"
        })
        .filter_map(|(_, d)| d["delta"]["partial_json"].as_str().map(|s| s.to_string()))
        .collect();
    assert_eq!(args0, "{\"a\":1}");
    assert_eq!(args1, "{\"b\":2}");
    let stop_count = pairs.iter().filter(|(ev, _)| ev == "content_block_stop").count();
    assert_eq!(stop_count, 2);
}

#[test]
fn stop_sequences_map_to_chat_stop() {
    let req = json!({
        "model": "claude",
        "max_tokens": 10,
        "stop_sequences": ["END", "STOP"],
        "messages": [{"role": "user", "content": "hi"}]
    });
    let out = anthropic_to_chat_request(&req, "target").unwrap();
    assert_eq!(out["stop"], json!(["END", "STOP"]));
}

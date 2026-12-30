use ccappproxy_lib::proxy::sse::{format_sse, format_sse_data, parse_sse_line, SseEvent};

fn ev(event: Option<&str>, data: &str) -> SseEvent {
    SseEvent {
        event: event.map(|s| s.to_string()),
        data: data.to_string(),
    }
}

#[test]
fn parse_two_events_incrementally_byte_by_byte() {
    let raw = "event: message_start\ndata: {\"type\":\"message_start\"}\n\nevent: ping\ndata: {\"type\":\"ping\"}\n\n";
    let mut buf: Vec<u8> = Vec::new();
    let mut events: Vec<SseEvent> = Vec::new();
    for b in raw.as_bytes() {
        buf.push(*b);
        while let Some(e) = parse_sse_line(&mut buf) {
            events.push(e);
        }
    }
    assert_eq!(
        events,
        vec![
            ev(Some("message_start"), "{\"type\":\"message_start\"}"),
            ev(Some("ping"), "{\"type\":\"ping\"}"),
        ]
    );
    assert!(buf.is_empty());
}

#[test]
fn partial_buffer_returns_none() {
    let mut buf = b"event: message_start\ndata: {\"type\":\"mess".to_vec();
    assert_eq!(parse_sse_line(&mut buf), None);
    assert!(!buf.is_empty());
}

#[test]
fn multi_line_data_joined_with_newline() {
    let mut buf = b"event: foo\ndata: line1\ndata: line2\n\n".to_vec();
    assert_eq!(
        parse_sse_line(&mut buf),
        Some(ev(Some("foo"), "line1\nline2"))
    );
}

#[test]
fn crlf_line_endings_handled() {
    let mut buf = b"event: message_start\r\ndata: {\"type\":\"message_start\"}\r\n\r\n".to_vec();
    assert_eq!(
        parse_sse_line(&mut buf),
        Some(ev(Some("message_start"), "{\"type\":\"message_start\"}"))
    );
    assert!(buf.is_empty());
}

#[test]
fn event_without_event_name() {
    let mut buf = b"data: {\"choices\":[]}\n\n".to_vec();
    assert_eq!(
        parse_sse_line(&mut buf),
        Some(ev(None, "{\"choices\":[]}"))
    );
}

#[test]
fn format_sse_exact_string() {
    assert_eq!(
        format_sse("content_block_delta", "{\"x\":1}"),
        bytes::Bytes::from("event: content_block_delta\ndata: {\"x\":1}\n\n")
    );
    assert_eq!(
        format_sse("", "{\"x\":1}"),
        bytes::Bytes::from("data: {\"x\":1}\n\n")
    );
    assert_eq!(
        format_sse_data("{\"x\":1}"),
        bytes::Bytes::from("data: {\"x\":1}\n\n")
    );
}

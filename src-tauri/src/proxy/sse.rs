use bytes::Bytes;

/// One parsed server-sent event.
#[derive(Debug, Clone, PartialEq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incrementally pop one complete event from `buf`.
///
/// Reads up to the next blank-line boundary (`\n\n`, or `\r\n\r\n`),
/// strips `event:` / `data:` prefixes, joins multiple `data:` lines with
/// `\n`, and removes consumed bytes from `buf`. Returns `None` when no
/// complete event is buffered yet.
pub fn parse_sse_line(buf: &mut Vec<u8>) -> Option<SseEvent> {
    // Find boundary: first occurrence of \n\n or \r\n\r\n.
    let mut boundary: Option<(usize, usize)> = None; // (content_len, total_len)
    let mut i = 0;
    while i < buf.len() {
        if i + 1 < buf.len() && buf[i] == b'\n' && buf[i + 1] == b'\n' {
            boundary = Some((i, i + 2));
            break;
        }
        if i + 3 < buf.len()
            && buf[i] == b'\r'
            && buf[i + 1] == b'\n'
            && buf[i + 2] == b'\r'
            && buf[i + 3] == b'\n'
        {
            boundary = Some((i, i + 4));
            break;
        }
        i += 1;
    }
    let (content_len, total_len) = boundary?;

    let raw = String::from_utf8_lossy(&buf[..content_len]).to_string();
    buf.drain(..total_len);

    let mut event: Option<String> = None;
    let mut data_lines: Vec<String> = Vec::new();
    for line in raw.split('\n') {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("event:") {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            event = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("data:") {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            data_lines.push(rest.to_string());
        }
    }

    Some(SseEvent {
        event,
        data: data_lines.join("\n"),
    })
}

/// Format a named SSE frame: `event: <event>\ndata: <data>\n\n`.
/// When `event` is empty the event line is omitted.
pub fn format_sse(event: &str, data: &str) -> Bytes {
    if event.is_empty() {
        format_sse_data(data)
    } else {
        Bytes::from(format!("event: {event}\ndata: {data}\n\n"))
    }
}

/// Format an unnamed SSE frame: `data: <data>\n\n`.
pub fn format_sse_data(data: &str) -> Bytes {
    Bytes::from(format!("data: {data}\n\n"))
}

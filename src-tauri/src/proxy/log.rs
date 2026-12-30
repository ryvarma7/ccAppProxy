//! Minimal request log: one redacted-free metadata line per proxied request.
//!
//! Only method, route, model ids, status, latency and token count are written.
//! Headers, bodies, keys, and proxy tokens are never logged.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Format a `SystemTime` as an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
fn iso8601_utc(now: SystemTime) -> String {
    let secs = now
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (h, m, s) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

fn rotate_if_needed(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() >= MAX_LOG_BYTES {
            let rotated: PathBuf = path.with_extension("log.1");
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(path, &rotated);
        }
    }
}

/// Append one request line to `path`. Errors are ignored.
#[allow(clippy::too_many_arguments)]
pub fn append_request(
    path: &Path,
    method: &str,
    route: &str,
    model_requested: &str,
    model_forwarded: &str,
    status: u16,
    latency_ms: u64,
    tokens_used: u64,
) {
    let _ = append_inner(
        path,
        method,
        route,
        model_requested,
        model_forwarded,
        status,
        latency_ms,
        tokens_used,
    );
}

fn append_inner(
    path: &Path,
    method: &str,
    route: &str,
    model_requested: &str,
    model_forwarded: &str,
    status: u16,
    latency_ms: u64,
    tokens_used: u64,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    rotate_if_needed(path);
    let sanitize = |s: &str| {
        s.chars()
            .map(|c| if c.is_control() || c == ' ' { '_' } else { c })
            .collect::<String>()
    };
    let line = format!(
        "{} {} {} model_requested={} model_forwarded={} status={} latency_ms={} tokens_used={}\n",
        iso8601_utc(SystemTime::now()),
        sanitize(method),
        sanitize(route),
        sanitize(model_requested),
        sanitize(model_forwarded),
        status,
        latency_ms,
        tokens_used,
    );
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso8601_formats_known_instants() {
        assert_eq!(iso8601_utc(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        // 2026-12-29T12:34:56Z
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_798_547_696);
        assert_eq!(iso8601_utc(t), "2026-12-29T12:34:56Z");
    }

    #[test]
    fn append_writes_single_line_with_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("proxy.log");
        append_request(&path, "POST", "/v1/messages", "claude-sonnet", "target:cheapest", 200, 42, 0);
        append_request(&path, "GET", "/v1/models", "", "", 200, 1, 0);
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains(" POST /v1/messages model_requested=claude-sonnet model_forwarded=target:cheapest status=200 latency_ms=42 tokens_used=0"), "{}", lines[0]);
        assert!(lines[0].ends_with('Z') || lines[0].contains("Z "), "{}", lines[0]);
    }
}

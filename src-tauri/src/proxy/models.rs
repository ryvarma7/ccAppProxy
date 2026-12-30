use crate::models::{AppModel, ModelMapping};
use serde_json::{json, Value};

/// Build an upstream endpoint URL from a profile `base_url` and an API path.
///
/// Strips trailing slashes and avoids doubling `/v1` when the base URL already
/// ends with `/v1` and the path starts with `/v1/`.
pub fn endpoint(base: &str, path: &str) -> String {
    let mut b = base.trim().trim_end_matches('/');
    let p = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    if p == "/v1" || p.starts_with("/v1/") {
        if let Some(stripped) = b.strip_suffix("/v1") {
            b = stripped;
        }
    }
    format!("{b}{p}")
}

/// Response body for the model-listing routes.
pub fn models_list(mapping: &ModelMapping) -> Value {
    json!({
        "object": "list",
        "data": [{
            "id": mapping.main,
            "object": "model",
            "created": 0,
            "owned_by": "ccAppProxy"
        }]
    })
}

/// `/claude-desktop/v1/models` body: Claude Desktop drops discovered models
/// whose IDs are not Claude-family (`anthropicFamilyTier`/`claude-*`), so the
/// selected Claude model is advertised here and the proxy maps it to the
/// profile's Main model.
pub fn claude_desktop_models_list(model: &AppModel) -> Value {
    let tier = model.tier.as_deref().unwrap_or("sonnet");
    json!({
        "object": "list",
        "data": [{
            "id": model.id,
            "object": "model",
            "created": 0,
            "owned_by": "ccAppProxy",
            "display_name": model.label,
            "labelOverride": model.label,
            "anthropic_family_tier": tier
        }],
        "has_more": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_handles_v1_suffix() {
        assert_eq!(
            endpoint("https://router.huggingface.co/", "/v1/messages"),
            "https://router.huggingface.co/v1/messages"
        );
        assert_eq!(
            endpoint("https://api.deepseek.com/v1", "/v1/chat/completions"),
            "https://api.deepseek.com/v1/chat/completions"
        );
    }
}

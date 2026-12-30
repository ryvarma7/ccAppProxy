use ccappproxy_lib::models::{claude_models, find_claude_model, map_model, ModelMapping};

#[test]
fn colon_model_id_survives_mapping() {
    let m = ModelMapping { main: "deepseek-ai/DeepSeek-V4.1-Flash:cheapest".into(), background: None, subagent: None };
    assert_eq!(map_model(&m, "claude-haiku-4-20250514"), "deepseek-ai/DeepSeek-V4.1-Flash:cheapest");
    assert_eq!(map_model(&m, "claude-sonnet-4-20250514"), "deepseek-ai/DeepSeek-V4.1-Flash:cheapest");
    assert_eq!(map_model(&m, "custom-model"), "deepseek-ai/DeepSeek-V4.1-Flash:cheapest");
}

#[test]
fn background_tier_override_used_for_haiku() {
    let m = ModelMapping { main: "a".into(), background: Some("b".into()), subagent: None };
    assert_eq!(map_model(&m, "claude-haiku-4-20250514"), "b");
    assert_eq!(map_model(&m, "claude-sonnet-4-20250514"), "a");
}

#[test]
fn claude_catalog_has_expected_entries() {
    let models = claude_models();
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["claude-opus-5-6", "claude-fable-5-2", "claude-sonnet-5-6", "claude-haiku-5-5"]
    );
    assert_eq!(models[0].label, "Opus 5.6");
    assert_eq!(models[0].tier.as_deref(), Some("opus"));
    assert_eq!(models[1].tier.as_deref(), Some("sonnet"));
    assert_eq!(models[3].tier.as_deref(), Some("haiku"));
}

#[test]
fn find_models_use_catalog_or_fallbacks() {
    assert_eq!(find_claude_model("claude-haiku-5-5").label, "Haiku 5.5");
    let fallback = find_claude_model("unknown-model");
    assert_eq!(fallback.id, "claude-opus-5-6");
    assert_eq!(fallback.label, "Opus 5.6");
    assert_eq!(fallback.tier.as_deref(), Some("opus"));
}

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Main,
    Background,
    Subagent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelMapping {
    pub main: String,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub subagent: Option<String>,
}

impl ModelMapping {
    pub fn solve(&self, tier: Tier) -> &str {
        match tier {
            Tier::Main => &self.main,
            Tier::Background => self.background.as_deref().unwrap_or(&self.main),
            Tier::Subagent => self.subagent.as_deref().unwrap_or(&self.main),
        }
    }
}

/// Map an inbound Claude model name to an upstream model ID.
/// `claude-*haiku*` uses the background tier when set; everything else uses main.
pub fn map_model(mapping: &ModelMapping, inbound: &str) -> String {
    if inbound.to_lowercase().contains("haiku") {
        if let Some(background) = &mapping.background {
            return background.clone();
        }
    }
    mapping.main.clone()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppModel {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub tier: Option<String>,
}

fn app_model(id: &str, label: &str, tier: Option<&str>) -> AppModel {
    AppModel {
        id: id.into(),
        label: label.into(),
        tier: tier.map(String::from),
    }
}

/// Claude models offered in the app's model picker.
pub fn claude_models() -> Vec<AppModel> {
    vec![
        app_model("claude-opus-5-6", "Opus 5.6", Some("opus")),
        app_model("claude-fable-5-2", "Fable 5.2", Some("sonnet")),
        app_model("claude-sonnet-5-6", "Sonnet 5.6", Some("sonnet")),
        app_model("claude-haiku-5-5", "Haiku 5.5", Some("haiku")),
    ]
}

/// Resolve a Claude model ID from the picker catalog, falling back to Opus 5.6.
pub fn find_claude_model(id: &str) -> AppModel {
    claude_models()
        .into_iter()
        .find(|m| m.id == id)
        .unwrap_or_else(|| app_model("claude-opus-5-6", "Opus 5.6", Some("opus")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solve_falls_back_to_main() {
        let m = ModelMapping {
            main: "main-model".into(),
            background: None,
            subagent: Some("sub-model".into()),
        };
        assert_eq!(m.solve(Tier::Main), "main-model");
        assert_eq!(m.solve(Tier::Background), "main-model");
        assert_eq!(m.solve(Tier::Subagent), "sub-model");
    }
}

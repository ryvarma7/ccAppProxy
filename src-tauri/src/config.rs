use std::fs;
use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::models::ModelMapping;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpstreamDialect {
    #[serde(rename = "anthropic")]
    Anthropic,
    #[serde(rename = "openai_chat")]
    OpenAiChat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub dialect: UpstreamDialect,
    pub models: ModelMapping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Comfortable,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    System,
    Blue,
    Graphite,
}

fn default_true() -> bool {
    true
}

fn default_selected_model() -> String {
    "claude-opus-5-6".into()
}

/// Generate a 32-hex-character local proxy token from 16 random bytes.
pub fn generate_token() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    let mut out = String::with_capacity(32);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub port: u16,
    pub active_profile: String,
    pub profiles: Vec<Profile>,
    pub connect_claude: bool,
    pub autostart: bool,
    pub theme: Theme,
    pub density: Density,
    #[serde(default)]
    pub accent: Accent,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Stable local proxy token, generated once and reused across toggles so
    /// connected apps never need a re-paste.
    #[serde(default)]
    pub proxy_token: String,
    #[serde(default)]
    pub onboarded: bool,
    #[serde(default = "default_selected_model")]
    pub selected_model: String,
}

impl AppConfig {
    pub fn default_for_dir(_dir: &Path) -> AppConfig {
        AppConfig {
            port: 15721,
            active_profile: String::new(),
            profiles: vec![],
            connect_claude: false,
            autostart: false,
            theme: Theme::System,
            density: Density::Comfortable,
            accent: Accent::System,
            close_to_tray: true,
            proxy_token: generate_token(),
            onboarded: false,
            selected_model: default_selected_model(),
        }
    }
}

pub fn config_dir() -> PathBuf {
    match std::env::var("APPDATA") {
        Ok(appdata) if !appdata.is_empty() => PathBuf::from(appdata).join("ccAppProxy"),
        _ => std::env::temp_dir().join("ccAppProxy"),
    }
}

pub fn load_config() -> Result<AppConfig, AppError> {
    load_config_at(&config_dir())
}

pub fn save_config(cfg: &AppConfig) -> Result<(), AppError> {
    save_config_at(&config_dir(), cfg)
}

pub fn load_config_at(dir: &Path) -> Result<AppConfig, AppError> {
    let path = dir.join("config.json");
    if !path.exists() {
        return Ok(AppConfig::default_for_dir(dir));
    }
    let text = fs::read_to_string(&path)?;
    serde_json::from_str(&text).map_err(|e| AppError::Config(e.to_string()))
}

pub fn save_config_at(dir: &Path, cfg: &AppConfig) -> Result<(), AppError> {
    fs::create_dir_all(dir)?;
    let json = serde_json::to_string_pretty(cfg).map_err(|e| AppError::Config(e.to_string()))?;
    let tmp = dir.join("config.json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, dir.join("config.json"))?;
    Ok(())
}

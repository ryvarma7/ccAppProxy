use ccappproxy_lib::config::{load_config_at, save_config_at, AppConfig};

#[test]
fn config_roundtrip_and_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig::default_for_dir(dir.path());
    assert_eq!(cfg.port, 15721);
    assert!(cfg.profiles.is_empty());
    assert_eq!(cfg.active_profile, "");
    assert!(!cfg.onboarded);
    assert_eq!(cfg.selected_model, "claude-opus-5-6");
    assert_eq!(cfg.proxy_token.len(), 32);
    assert!(cfg.proxy_token.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(cfg.close_to_tray);
    assert!(!cfg.connect_claude);
    save_config_at(dir.path(), &cfg).unwrap();
    assert_eq!(load_config_at(dir.path()).unwrap(), cfg);
}

#[test]
fn default_tokens_are_unique() {
    let dir = tempfile::tempdir().unwrap();
    let a = AppConfig::default_for_dir(dir.path());
    let b = AppConfig::default_for_dir(dir.path());
    assert_ne!(a.proxy_token, b.proxy_token);
}

#[test]
fn legacy_config_without_new_fields_loads_with_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = r#"{
        "port": 15721,
        "active_profile": "",
        "profiles": [],
        "connect_claude": false,
        "autostart": false,
        "theme": "system",
        "density": "comfortable",
        "proxy_token": "legacytoken1234"
    }"#;
    std::fs::write(dir.path().join("config.json"), legacy).unwrap();
    let cfg = load_config_at(dir.path()).unwrap();
    assert!(!cfg.onboarded);
    assert_eq!(cfg.selected_model, "claude-opus-5-6");
    assert_eq!(cfg.proxy_token, "legacytoken1234");
    assert!(cfg.close_to_tray);
}

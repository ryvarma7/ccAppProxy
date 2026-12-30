use std::fs;
use std::path::PathBuf;

use ccappproxy_lib::clients::claude_desktop::ClaudeDesktopWriter;
use ccappproxy_lib::clients::{
    recover_on_startup, ChangeRecord, ClientConfig, ConnectCtx,
};
use ccappproxy_lib::error::AppError;
use ccappproxy_lib::journal::{
    append_journal, clear_journal, journal_path, load_journal, remove_journal_record,
    save_journal,
};
use ccappproxy_lib::models::ModelMapping;

fn ctx(port: u16) -> ConnectCtx {
    ConnectCtx {
        port,
        token: "tok-abc".into(),
        mapping: ModelMapping {
            main: "deepseek-v4:cheapest".into(),
            background: Some("qwen-small".into()),
            subagent: None,
        },
        base_url_for_model: "https://router.huggingface.co".into(),
        journal_dir: None,
    }
}

fn ctx_journal(port: u16, dir: &std::path::Path) -> ConnectCtx {
    let mut c = ctx(port);
    c.journal_dir = Some(dir.to_path_buf());
    c
}

#[test]
fn claude_apply_creates_and_merges() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("claude_desktop_config.json");
    let original = br#"{"keep":true}"#;
    fs::write(&path, original).unwrap();

    let writer = ClaudeDesktopWriter::at(root.path());
    let rec = writer.apply(&ctx(15721)).unwrap();

    assert_eq!(rec.client, "claude-desktop");
    assert_eq!(rec.path, path);
    assert!(!rec.created);
    let backup = rec.backup_path.as_ref().expect("backup path");
    assert_eq!(backup.parent().unwrap().file_name().unwrap(), "ccappproxy-backups");
    assert!(backup.file_name().unwrap().to_string_lossy().starts_with("claude-desktop-"));
    assert_eq!(fs::read(backup).unwrap(), original);

    let merged: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(merged["keep"], serde_json::json!(true));
    assert_eq!(merged["inferenceProvider"], serde_json::json!("gateway"));
    assert_eq!(
        merged["inferenceGatewayBaseUrl"],
        serde_json::json!("http://127.0.0.1:15721/claude-desktop")
    );
    assert_eq!(merged["inferenceGatewayApiKey"], serde_json::json!("tok-abc"));
    assert_eq!(merged["inferenceGatewayAuthScheme"], serde_json::json!("bearer"));
}

#[test]
fn claude_restore_byte_exact() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("claude_desktop_config.json");
    let original = b"{\n  \"keep\": true,\n  \"nested\": {\"a\": 1}\n}\n";
    fs::write(&path, original).unwrap();

    let writer = ClaudeDesktopWriter::at(root.path());
    let rec = writer.apply(&ctx(15722)).unwrap();
    assert_ne!(fs::read(&path).unwrap(), original);

    writer.restore(&rec).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn claude_missing_file_created_then_deleted() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("claude_desktop_config.json");
    assert!(!path.exists());

    let writer = ClaudeDesktopWriter::at(root.path());
    let rec = writer.apply(&ctx(15723)).unwrap();
    assert!(rec.created);
    assert!(rec.backup_path.is_none());
    assert!(path.exists());

    writer.restore(&rec).unwrap();
    assert!(!path.exists());
}

#[test]
fn claude_invalid_json_config_error() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("claude_desktop_config.json");
    let original = b"{not json";
    fs::write(&path, original).unwrap();

    let writer = ClaudeDesktopWriter::at(root.path());
    let err = writer.apply(&ctx(15724)).unwrap_err();
    assert!(matches!(err, AppError::Config(_)), "got {err:?}");
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!root.path().join("ccappproxy-backups").exists());
}

#[test]
fn journal_written_before_mutation_and_cleared_after_restore() {
    let journal_dir = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("claude_desktop_config.json");
    fs::write(&path, b"{\"keep\": true}").unwrap();

    let writer = ClaudeDesktopWriter::at(root.path());
    let rec = writer.apply(&ctx_journal(15729, journal_dir.path())).unwrap();

    // Journal must already hold the real record (with real backup_path) after apply.
    assert!(journal_path(journal_dir.path()).exists());
    let records = load_journal(journal_dir.path()).unwrap();
    assert_eq!(records, vec![rec.clone()]);
    assert!(rec.backup_path.is_some());

    writer.restore(&rec).unwrap();
    clear_journal(journal_dir.path()).unwrap();
    assert!(!journal_path(journal_dir.path()).exists());
    assert!(load_journal(journal_dir.path()).unwrap().is_empty());
}

#[test]
fn recover_on_startup_restores_after_simulated_crash() {
    let journal_dir = tempfile::tempdir().unwrap();
    let claude_root = tempfile::tempdir().unwrap();

    let claude_path = claude_root.path().join("claude_desktop_config.json");
    let claude_original = b"{\"keep\": true}\n";
    fs::write(&claude_path, claude_original).unwrap();

    {
        let cw = ClaudeDesktopWriter::at(claude_root.path());
        cw.apply(&ctx_journal(15730, journal_dir.path())).unwrap();
    }
    assert_eq!(load_journal(journal_dir.path()).unwrap().len(), 1);
    assert_ne!(fs::read(&claude_path).unwrap(), claude_original);

    // Simulated crash: writer dropped, no restore ran.
    recover_on_startup(journal_dir.path(), claude_root.path()).unwrap();

    assert_eq!(fs::read(&claude_path).unwrap(), claude_original);
    assert!(load_journal(journal_dir.path()).unwrap().is_empty());
}

#[test]
fn journal_atomic_save_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let records = vec![
        ChangeRecord {
            client: "claude-desktop".into(),
            path: PathBuf::from("/tmp/a/claude_desktop_config.json"),
            backup_path: Some(PathBuf::from("/tmp/a/ccappproxy-backups/claude-desktop-1.json")),
            created: false,
        },
        ChangeRecord {
            client: "claude-desktop".into(),
            path: PathBuf::from("/tmp/b/claude_desktop_config.json"),
            backup_path: None,
            created: true,
        },
    ];
    save_journal(dir.path(), &records).unwrap();
    assert!(journal_path(dir.path()).exists());
    assert_eq!(load_journal(dir.path()).unwrap(), records);

    // Missing journal loads as empty.
    let empty_dir = tempfile::tempdir().unwrap();
    assert!(load_journal(empty_dir.path()).unwrap().is_empty());
}

#[test]
fn crash_after_journal_append_before_config_write_is_recoverable() {
    let journal_dir = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("claude_desktop_config.json");
    let original = b"{\"keep\": true}\n";
    fs::write(&path, original).unwrap();

    // Simulate: backup created, record appended, crash before config write.
    let backup_dir = root.path().join("ccappproxy-backups");
    fs::create_dir_all(&backup_dir).unwrap();
    let backup = backup_dir.join("claude-desktop-crash.json");
    fs::write(&backup, original).unwrap();
    let rec = ChangeRecord {
        client: "claude-desktop".into(),
        path: path.clone(),
        backup_path: Some(backup.clone()),
        created: false,
    };
    append_journal(journal_dir.path(), &rec).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);

    recover_on_startup(journal_dir.path(), root.path()).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(load_journal(journal_dir.path()).unwrap().is_empty());
}

#[test]
fn recover_rejects_record_outside_expected_root() {
    let journal_dir = tempfile::tempdir().unwrap();
    let claude_root = tempfile::tempdir().unwrap();
    let other_root = tempfile::tempdir().unwrap();

    let rogue = other_root.path().join("claude_desktop_config.json");
    fs::write(&rogue, b"{}").unwrap();
    let rec = ChangeRecord {
        client: "claude-desktop".into(),
        path: rogue.clone(),
        backup_path: None,
        created: true,
    };
    save_journal(journal_dir.path(), &[rec]).unwrap();

    let err = recover_on_startup(journal_dir.path(), claude_root.path())
        .unwrap_err();
    assert!(matches!(err, AppError::Config(_)), "got {err:?}");
    assert!(rogue.exists());
    assert_eq!(load_journal(journal_dir.path()).unwrap().len(), 1);
}

#[test]
fn remove_journal_record_removes_only_matching_record() {
    let dir = tempfile::tempdir().unwrap();
    let a = ChangeRecord {
        client: "claude-desktop".into(),
        path: PathBuf::from("/tmp/a/claude_desktop_config.json"),
        backup_path: None,
        created: true,
    };
    let b = ChangeRecord {
        client: "claude-desktop".into(),
        path: PathBuf::from("/tmp/a/claude_desktop_config.json"),
        backup_path: None,
        created: true,
    };
    save_journal(dir.path(), &[a.clone()]).unwrap();
    append_journal(dir.path(), &b).unwrap();
    remove_journal_record(dir.path(), &b).unwrap();
    assert_eq!(load_journal(dir.path()).unwrap(), vec![a]);
}

#[test]
fn old_journal_record_without_catalog_fields_loads() {
    let journal_dir = tempfile::tempdir().unwrap();
    let legacy = r#"[{"client":"claude-desktop","path":"C:\\x\\claude_desktop_config.json","backup_path":null,"created":true}]"#;
    fs::write(journal_path(journal_dir.path()), legacy).unwrap();
    let loaded = load_journal(journal_dir.path()).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].client, "claude-desktop");
    assert!(loaded[0].backup_path.is_none());
}

#[test]
fn recover_rejects_backup_path_outside_backup_dir() {
    let journal_dir = tempfile::tempdir().unwrap();
    let claude_root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let cfg_path = claude_root.path().join("claude_desktop_config.json");
    fs::write(&cfg_path, b"{}").unwrap();
    fs::write(claude_root.path().join("claude_desktop_config.json.bak"), b"{}").unwrap();
    let rogue_backup = other.path().join("claude-desktop-1.json");
    fs::write(&rogue_backup, b"{}").unwrap();
    let rec = ChangeRecord {
        client: "claude-desktop".into(),
        path: cfg_path.clone(),
        backup_path: Some(rogue_backup),
        created: false,
    };
    save_journal(journal_dir.path(), &[rec]).unwrap();
    let err = recover_on_startup(journal_dir.path(), claude_root.path()).unwrap_err();
    assert!(matches!(err, AppError::Config(_)), "got {err:?}");
}

#[test]
fn recover_rejects_parent_dir_components() {
    let journal_dir = tempfile::tempdir().unwrap();
    let claude_root = tempfile::tempdir().unwrap();
    let cfg_path = claude_root.path().join("sub").join("..").join("claude_desktop_config.json");
    let rec = ChangeRecord {
        client: "claude-desktop".into(),
        path: cfg_path,
        backup_path: None,
        created: true,
    };
    save_journal(journal_dir.path(), &[rec]).unwrap();
    let err = recover_on_startup(journal_dir.path(), claude_root.path()).unwrap_err();
    assert!(matches!(err, AppError::Config(_)), "got {err:?}");
}

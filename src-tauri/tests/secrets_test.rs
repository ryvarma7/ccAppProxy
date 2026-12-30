use ccappproxy_lib::config::{save_config_at, AppConfig};
use ccappproxy_lib::secrets::SecretStore;

#[test]
fn in_memory_set_get_delete_roundtrip() {
    let store = SecretStore::new_in_memory();
    assert!(store.get("profile-a").unwrap().is_none());
    assert_eq!(store.set("profile-a", "sk-test-123").unwrap(), ());
    assert_eq!(
        store.get("profile-a").unwrap(),
        Some("sk-test-123".to_string())
    );
    assert_eq!(store.delete("profile-a").unwrap(), ());
    assert!(store.get("profile-a").unwrap().is_none());
    // delete of missing entry is okay
    assert_eq!(store.delete("profile-a").unwrap(), ());
}

#[test]
fn in_memory_profiles_are_isolated() {
    let store = SecretStore::new_in_memory();
    store.set("p1", "key-1").unwrap();
    store.set("p2", "key-2").unwrap();
    assert_eq!(store.get("p1").unwrap(), Some("key-1".to_string()));
    assert_eq!(store.get("p2").unwrap(), Some("key-2".to_string()));
    store.delete("p1").unwrap();
    assert!(store.get("p1").unwrap().is_none());
    assert_eq!(store.get("p2").unwrap(), Some("key-2".to_string()));
}

struct CredGuard {
    store: SecretStore,
    profile: String,
}

impl Drop for CredGuard {
    fn drop(&mut self) {
        let _ = self.store.delete(&self.profile);
    }
}

#[test]
fn real_credential_manager_roundtrip() {
    if std::env::var("SKIP_CRED_TESTS").is_ok() {
        return;
    }
    let store = SecretStore::new();
    let profile = format!("test-profile-{}", std::process::id());
    let _guard = CredGuard {
        store: store.clone(),
        profile: profile.clone(),
    };
    let key = format!("sk-real-test-{}", std::process::id());
    store.set(&profile, &key).unwrap();
    // Verify the real Windows credential exists under the exact target
    // `CcAppProxy:<profile_id>` with username = profile_id.
    let exact_target = format!("CcAppProxy:{}", profile);
    let direct = keyring::Entry::new_with_target(&exact_target, "CcAppProxy", &profile).unwrap();
    assert_eq!(direct.get_password().unwrap(), key);
    assert_eq!(store.get(&profile).unwrap(), Some(key));
    store.delete(&profile).unwrap();
    assert!(store.get(&profile).unwrap().is_none());
}

#[test]
fn in_memory_debug_redacts_secret() {
    let store = SecretStore::new_in_memory();
    store.set("p1", "sk-debug-secret").unwrap();
    let printed = format!("{:?}", store);
    assert!(!printed.contains("sk-debug-secret"));
    assert!(printed.contains("redacted"));
}

#[test]
fn config_json_never_contains_secret() {
    let store = SecretStore::new_in_memory();
    let dir = tempfile::tempdir().unwrap();
    let key = "sk-super-secret-value-xyz";
    store.set("huggingface", key).unwrap();

    let cfg = AppConfig::default_for_dir(dir.path());
    save_config_at(dir.path(), &cfg).unwrap();

    let json = std::fs::read_to_string(dir.path().join("config.json")).unwrap();
    assert!(!json.contains(key));
    assert!(!json.contains("sk-super-secret"));
}

//! Uninstall cleanup.
//!
//! Invoked from the NSIS uninstaller through `ccappproxy.exe --uninstall-cleanup`
//! (before the installed files are removed). Best-effort: cleanup failures must
//! never block uninstallation.

use std::fs;
use std::path::Path;

use serde_json::Value;

/// Key names in Claude Desktop's config that belong to the 3P gateway setup.
const GATEWAY_KEY_PREFIX: &str = "inference";
const DEPLOYMENT_MODE_KEY: &str = "deploymentMode";

/// Run the full uninstall cleanup for the current user.
pub fn run_uninstall_cleanup() {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            let _ = remove_dir_all(&Path::new(&appdata).join("ccAppProxy"));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.is_empty() {
            let local = Path::new(&local);
            // Tauri's WebView2 user data directory (identifier from tauri.conf.json).
            let _ = remove_dir_all(&local.join("com.ccappproxy.app"));
            cleanup_claude_desktop_at(&local.join("Claude-3p"));
        }
    }
    delete_all_ccappproxy_credentials();
    remove_autostart_entries();
}

fn remove_dir_all(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

/// Remove ccAppProxy and Claude Desktop 3P gateway state from a Claude-3p root.
/// Only touches files this app created/used; other Claude Desktop data is kept.
pub fn cleanup_claude_desktop_at(root: &Path) {
    if !root.exists() {
        return;
    }
    let _ = remove_dir_all(&root.join("configLibrary"));
    let _ = remove_dir_all(&root.join("ccappproxy-backups"));
    for name in ["custom3p-anthropic-console.json", "custom3p-bootstrap-oidc.json"] {
        let path = root.join(name);
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }
    let _ = clean_claude_config_file(&root.join("claude_desktop_config.json"));
}

/// Remove gateway keys and `deploymentMode` from a Claude Desktop config file.
/// Leaves the rest of the JSON untouched; no-op for missing/invalid files.
pub fn clean_claude_config_file(path: &Path) -> std::io::Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let bytes = fs::read(path)?;
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(false);
    };
    let Some(object) = value.as_object_mut() else {
        return Ok(false);
    };
    let changed = strip_gateway_keys(object);
    if !changed {
        return Ok(false);
    }
    let pretty = serde_json::to_string_pretty(&value).map_err(std::io::Error::other)?;
    fs::write(path, pretty.as_bytes())?;
    Ok(true)
}

/// Remove keys that ccAppProxy / Claude's 3P gateway setup added.
/// Returns true when at least one key was removed.
pub fn strip_gateway_keys(object: &mut serde_json::Map<String, Value>) -> bool {
    let before = object.len();
    object.retain(|key, _| {
        key != DEPLOYMENT_MODE_KEY && !key.starts_with(GATEWAY_KEY_PREFIX)
    });
    object.len() != before
}

#[cfg(windows)]
fn delete_all_ccappproxy_credentials() {
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredEnumerateW, CredFree, CREDENTIALW, CRED_TYPE_GENERIC,
    };
    let filter: Vec<u16> = "CcAppProxy:*".encode_utf16().chain(std::iter::once(0)).collect();
    let mut count: u32 = 0;
    let mut creds: *mut *mut CREDENTIALW = std::ptr::null_mut();
    unsafe {
        if CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut creds) == 0 {
            return;
        }
        if !creds.is_null() {
            for i in 0..count as usize {
                let cred = *creds.add(i);
                if cred.is_null() {
                    continue;
                }
                let target = (*cred).TargetName;
                if target.is_null() {
                    continue;
                }
                let mut len = 0usize;
                while *target.add(len) != 0 {
                    len += 1;
                }
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(target, len));
                if name.starts_with("CcAppProxy:") {
                    CredDeleteW(target, CRED_TYPE_GENERIC, 0);
                }
            }
            CredFree(creds as *const _);
        }
    }
}

#[cfg(not(windows))]
fn delete_all_ccappproxy_credentials() {}

#[cfg(windows)]
fn remove_autostart_entries() {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, HKEY_CURRENT_USER};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let run_key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let approved_key =
        wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
    for (subkey, value_name) in [
        (&run_key, "ccAppProxy"),
        (&run_key, "ccappproxy"),
        (&approved_key, "ccAppProxy"),
        (&approved_key, "ccappproxy"),
    ] {
        let name = wide(value_name);
        unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, subkey.as_ptr(), name.as_ptr());
        }
    }
}

#[cfg(not(windows))]
fn remove_autostart_entries() {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strip_gateway_keys_removes_only_gateway_state() {
        let mut object = json!({
            "preferences": {"keep": true},
            "coworkUserFilesPath": "C:/Users/x/Claude",
            "deploymentMode": "3p",
            "inferenceProvider": "gateway",
            "inferenceGatewayBaseUrl": "http://127.0.0.1:15721/claude-desktop",
            "inferenceGatewayApiKey": "token",
            "inferenceGatewayAuthScheme": "bearer",
            "inferenceCredentialKind": "static"
        })
        .as_object()
        .unwrap()
        .clone();
        assert!(strip_gateway_keys(&mut object));
        assert!(object.get("preferences").is_some());
        assert!(object.get("coworkUserFilesPath").is_some());
        assert!(object.get("deploymentMode").is_none());
        assert!(!object.keys().any(|k| k.starts_with("inference")));
        // Second run is a no-op.
        assert!(!strip_gateway_keys(&mut object));
    }

    #[test]
    fn cleanup_claude_desktop_removes_profile_and_keeps_other_data() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("configLibrary")).unwrap();
        fs::write(root.path().join("configLibrary").join("_meta.json"), "{}").unwrap();
        fs::create_dir_all(root.path().join("ccappproxy-backups")).unwrap();
        fs::write(root.path().join("ccappproxy-backups").join("b.json"), "{}").unwrap();
        fs::write(root.path().join("custom3p-anthropic-console.json"), "{}").unwrap();
        fs::write(
            root.path().join("claude_desktop_config.json"),
            serde_json::to_vec(&json!({
                "preferences": {"keep": true},
                "deploymentMode": "3p",
                "inferenceProvider": "gateway",
                "inferenceGatewayBaseUrl": "http://127.0.0.1:15721/claude-desktop"
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(root.path().join("config.json"), "{\"keep\":true}").unwrap();

        cleanup_claude_desktop_at(root.path());

        assert!(!root.path().join("configLibrary").exists());
        assert!(!root.path().join("ccappproxy-backups").exists());
        assert!(!root.path().join("custom3p-anthropic-console.json").exists());
        assert!(root.path().join("config.json").exists());
        let cfg: Value =
            serde_json::from_str(&fs::read_to_string(root.path().join("claude_desktop_config.json")).unwrap()).unwrap();
        assert_eq!(cfg["preferences"]["keep"], json!(true));
        assert!(cfg.get("deploymentMode").is_none());
        assert!(cfg.get("inferenceProvider").is_none());
        assert!(cfg.get("inferenceGatewayBaseUrl").is_none());
    }

    #[test]
    fn cleanup_handles_missing_and_invalid_files() {
        let root = tempfile::tempdir().unwrap();
        cleanup_claude_desktop_at(&root.path().join("missing"));
        fs::write(root.path().join("claude_desktop_config.json"), "{not json").unwrap();
        cleanup_claude_desktop_at(root.path());
        assert_eq!(
            fs::read_to_string(root.path().join("claude_desktop_config.json")).unwrap(),
            "{not json"
        );
    }
}

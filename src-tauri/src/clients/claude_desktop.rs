use std::fs;
use std::path::{Path, PathBuf};

use crate::clients::{
    backup_dir_for, default_claude_root, timestamp_millis, ChangeRecord, ClientConfig, ConnectCtx,
    CLIENT_CLAUDE_DESKTOP,
};
use crate::error::AppError;
use crate::journal::{append_journal, remove_journal_record};

pub const CONFIG_FILE_NAME: &str = "claude_desktop_config.json";

pub struct ClaudeDesktopWriter {
    root: PathBuf,
}

impl ClaudeDesktopWriter {
    pub fn new() -> Self {
        ClaudeDesktopWriter {
            root: default_claude_root(),
        }
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        ClaudeDesktopWriter { root: root.into() }
    }
}

impl Default for ClaudeDesktopWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientConfig for ClaudeDesktopWriter {
    fn config_path(&self) -> PathBuf {
        self.root.join(CONFIG_FILE_NAME)
    }

    fn apply(&self, ctx: &ConnectCtx) -> Result<ChangeRecord, AppError> {
        let path = self.config_path();

        // (a) Read and validate existing JSON before touching anything.
        let (mut object, existing_bytes) = if path.exists() {
            let bytes = fs::read(&path)?;
            let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| {
                AppError::Config(format!("invalid JSON in {}: {e}", path.display()))
            })?;
            let obj = value.as_object().cloned().ok_or_else(|| {
                AppError::Config(format!("{} must contain a JSON object", path.display()))
            })?;
            (obj, Some(bytes))
        } else {
            (serde_json::Map::new(), None)
        };

        // (b) Build the change record; back up existing file first.
        let (backup_path, created) = match existing_bytes {
            Some(bytes) => {
                let dir = backup_dir_for(&path);
                fs::create_dir_all(&dir)?;
                let backup = dir.join(format!(
                    "{CLIENT_CLAUDE_DESKTOP}-{}.json",
                    timestamp_millis()
                ));
                fs::write(&backup, &bytes)?;
                (Some(backup), false)
            }
            None => (None, true),
        };

        let rec = ChangeRecord {
            client: CLIENT_CLAUDE_DESKTOP.into(),
            path: path.clone(),
            backup_path,
            created,
        };

        // (c) Append to the journal BEFORE any mutation of the config file.
        if let Some(dir) = &ctx.journal_dir {
            append_journal(dir, &rec)?;
        }

        object.insert(
            "inferenceProvider".into(),
            serde_json::Value::String("gateway".into()),
        );
        object.insert(
            "inferenceGatewayBaseUrl".into(),
            serde_json::Value::String(format!("http://127.0.0.1:{}/claude-desktop", ctx.port)),
        );
        object.insert(
            "inferenceGatewayApiKey".into(),
            serde_json::Value::String(ctx.token.clone()),
        );
        object.insert(
            "inferenceGatewayAuthScheme".into(),
            serde_json::Value::String("bearer".into()),
        );

        let pretty = serde_json::to_string_pretty(&serde_json::Value::Object(object))
            .map_err(|e| AppError::Config(format!("failed to serialize config: {e}")))?;

        // (d) Write config atomically. On failure, roll back the journal record
        // (best effort) and leave the original file untouched.
        if let Err(err) = write_atomic(&path, pretty.as_bytes()) {
            if let Some(dir) = &ctx.journal_dir {
                let _ = remove_journal_record(dir, &rec);
            }
            return Err(err);
        }

        Ok(rec)
    }

    fn restore(&self, rec: &ChangeRecord) -> Result<(), AppError> {
        if rec.created {
            remove_if_exists(&rec.path)?;
            return Ok(());
        }
        let backup = rec.backup_path.as_ref().ok_or_else(|| {
            AppError::Config(format!(
                "journal record for {} has no backup path",
                rec.path.display()
            ))
        })?;
        if !backup.exists() {
            return Err(AppError::Config(format!(
                "backup file missing: {}",
                backup.display()
            )));
        }
        if let Some(parent) = rec.path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(backup, &rec.path)?;
        Ok(())
    }
}

pub(crate) fn remove_if_exists(path: &Path) -> Result<(), AppError> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let parent = path.parent().ok_or_else(|| {
        AppError::Config(format!("path has no parent: {}", path.display()))
    })?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config"),
        timestamp_millis()
    ));
    fs::write(&tmp, bytes)?;
    // Rename replaces an existing destination atomically on Windows and Unix.
    // Never delete the destination first: a transient lock would erase user config.
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::Io(err.to_string()));
    }
    Ok(())
}

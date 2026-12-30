pub mod claude_desktop;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::journal::{clear_journal, load_journal};
use crate::models::ModelMapping;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectCtx {
    pub port: u16,
    pub token: String,
    pub mapping: ModelMapping,
    /// Upstream base URL or provider name. Catalog metadata only; never used in URLs.
    pub base_url_for_model: String,
    /// When set, writers append a ChangeRecord here BEFORE mutating config files.
    #[serde(default)]
    pub journal_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeRecord {
    pub client: String,
    pub path: PathBuf,
    pub backup_path: Option<PathBuf>,
    pub created: bool,
}

pub trait ClientConfig {
    fn apply(&self, ctx: &ConnectCtx) -> Result<ChangeRecord, AppError>;
    fn restore(&self, rec: &ChangeRecord) -> Result<(), AppError>;
    fn config_path(&self) -> PathBuf;
}

pub const CLIENT_CLAUDE_DESKTOP: &str = "claude-desktop";

pub fn default_claude_root() -> PathBuf {
    match std::env::var("LOCALAPPDATA") {
        Ok(local) if !local.is_empty() => PathBuf::from(local).join("Claude-3p"),
        _ => std::env::temp_dir().join("Claude-3p"),
    }
}

/// Backups for a config file live in `<parent of config file>/ccappproxy-backups`.
pub fn backup_dir_for(path: &Path) -> PathBuf {
    match path.parent() {
        Some(parent) => parent.join("ccappproxy-backups"),
        None => PathBuf::from("ccappproxy-backups"),
    }
}

pub(crate) fn timestamp_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Normalize a path for prefix comparison without requiring it to exist.
fn normalized(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        use std::path::Component;
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn has_parent_dir(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

pub(crate) fn validate_record_under_root(
    rec: &ChangeRecord,
    expected_root: &Path,
) -> Result<(), AppError> {
    if has_parent_dir(&rec.path) {
        return Err(AppError::Config(format!(
            "journal record for client '{}' contains '..' in path: {}",
            rec.client,
            rec.path.display()
        )));
    }
    let path = normalized(&rec.path);
    let root = normalized(expected_root);
    let path_cmp = if path.exists() {
        fs_canonical(&path)
    } else {
        path.clone()
    };
    let root_cmp = if root.exists() {
        fs_canonical(&root)
    } else {
        root.clone()
    };
    if !(path_cmp.starts_with(&root_cmp) || path.starts_with(&root)) {
        return Err(AppError::Config(format!(
            "journal record for client '{}' points outside expected root {}: {}",
            rec.client,
            expected_root.display(),
            rec.path.display()
        )));
    }
    // Validate any backup paths against the expected backup directory.
    let expected_backup_dir = backup_dir_for(&rec.path);
    let expected_backup_cmp = {
        let b = normalized(&expected_backup_dir);
        if b.exists() {
            fs_canonical(&b)
        } else {
            b
        }
    };
    let backup_root = normalized(&fs_canonical(&root)) ;
    for backup in rec.backup_path.iter() {
        if has_parent_dir(backup) {
            return Err(AppError::Config(format!(
                "journal record for client '{}' contains '..' in backup path: {}",
                rec.client,
                backup.display()
            )));
        }
        let b = normalized(backup);
        let b_cmp = if b.exists() { fs_canonical(&b) } else { b.clone() };
        let under_expected_backup = b_cmp.starts_with(&expected_backup_cmp) || b.starts_with(&expected_backup_cmp);
        if !(under_expected_backup && b_cmp.starts_with(&backup_root)) {
            return Err(AppError::Config(format!(
                "journal record for client '{}' has backup outside expected backup dir {}: {}",
                rec.client,
                expected_backup_dir.display(),
                backup.display()
            )));
        }
    }
    Ok(())
}

fn fs_canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn recover_on_startup(
    journal_dir: &Path,
    claude_root: &Path,
) -> Result<(), AppError> {
    let records = load_journal(journal_dir)?;
    if records.is_empty() {
        return Ok(());
    }
    // Validate every record against its expected root before restoring anything.
    for rec in &records {
        match rec.client.as_str() {
            CLIENT_CLAUDE_DESKTOP => validate_record_under_root(rec, claude_root)?,
            other => {
                return Err(AppError::Config(format!(
                    "journal references unknown client: {other}"
                )));
            }
        }
    }
    // Restore in reverse order (last write first) so earlier backups win.
    for rec in records.iter().rev() {
        match rec.client.as_str() {
            CLIENT_CLAUDE_DESKTOP => {
                let writer = claude_desktop::ClaudeDesktopWriter::at(claude_root);
                writer.restore(rec)?;
            }
            other => {
                return Err(AppError::Config(format!(
                    "journal references unknown client: {other}"
                )));
            }
        }
    }
    clear_journal(journal_dir)
}

/// Convenience wrapper using real default client roots.
pub fn recover_on_startup_defaults(journal_dir: &Path) -> Result<(), AppError> {
    recover_on_startup(journal_dir, &default_claude_root())
}

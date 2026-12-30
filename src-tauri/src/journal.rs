use std::fs;
use std::path::{Path, PathBuf};

use crate::clients::ChangeRecord;
use crate::error::AppError;

pub fn journal_path(dir: &Path) -> PathBuf {
    dir.join("journal.json")
}

pub fn load_journal(dir: &Path) -> Result<Vec<ChangeRecord>, AppError> {
    let path = journal_path(dir);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&path)?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&text)
        .map_err(|e| AppError::Config(format!("invalid journal at {}: {e}", path.display())))
}

pub fn save_journal(dir: &Path, records: &[ChangeRecord]) -> Result<(), AppError> {
    fs::create_dir_all(dir)?;
    let json = serde_json::to_string_pretty(records)
        .map_err(|e| AppError::Config(format!("failed to serialize journal: {e}")))?;
    let path = journal_path(dir);
    let tmp = dir.join(format!(
        "journal.json.tmp-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::write(&tmp, json)?;
    // rename replaces an existing destination atomically on Windows and Unix.
    // Never delete the destination first: a transient lock would erase the journal.
    if let Err(err) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::Io(err.to_string()));
    }
    Ok(())
}

pub fn append_journal(dir: &Path, rec: &ChangeRecord) -> Result<(), AppError> {
    let mut records = load_journal(dir)?;
    records.push(rec.clone());
    save_journal(dir, &records)
}

/// Best-effort removal of a single record (used to roll back a failed apply).
pub fn remove_journal_record(dir: &Path, rec: &ChangeRecord) -> Result<(), AppError> {
    let mut records = load_journal(dir)?;
    if let Some(pos) = records.iter().rposition(|r| r == rec) {
        records.remove(pos);
        save_journal(dir, &records)?;
    }
    Ok(())
}

pub fn clear_journal(dir: &Path) -> Result<(), AppError> {
    let path = journal_path(dir);
    if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(())
}

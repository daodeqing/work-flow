use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::path_or_ancestor_is_non_dir;
use crate::db::execute_batch_with_retry;
use crate::dto::sync::SyncRollbackResponse;
use crate::error::{WpError, WpResult};
use crate::projects::canonicalize_best_effort;
use crate::sync::managed_block::is_xdt_managed_marker_file;
use crate::workspace::{atomic_write_bytes, is_reparse_or_symlink, strip_verbatim_prefix};

#[derive(Debug, Clone)]
pub struct BackupTargetSpec {
    pub client: String,
    pub target_path: PathBuf,
}

struct BackupRecord {
    row_id: String,
    client_str: String,
    target_str: String,
    bak_str: String,
    digest: Option<String>,
    existed_before: i64,
}

fn is_protected_xdt_target(path: &Path) -> bool {
    is_xdt_managed_marker_file(path)
        || canonicalize_best_effort(path)
            .as_deref()
            .is_some_and(is_xdt_managed_marker_file)
}

pub fn create_backup_batch(
    conn: &Connection,
    data_root: &Path,
    operation: &str,
    targets: &[BackupTargetSpec],
) -> WpResult<String> {
    let batch_id = Uuid::new_v4().to_string();
    let short_id = &batch_id[..8];
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let created_at = Utc::now().to_rfc3339();
    let backup_dir = data_root
        .join("backups")
        .join(format!("{stamp}_{short_id}"));
    std::fs::create_dir_all(&backup_dir)?;

    let mut records: Vec<BackupRecord> = Vec::with_capacity(targets.len());

    for (idx, target) in targets.iter().enumerate() {
        if is_protected_xdt_target(&target.target_path) {
            return Err(WpError::PathSafety(format!(
                "refusing to backup or modify protected file '{}'",
                target.target_path.display()
            )));
        }

        let row_id = Uuid::new_v4().to_string();
        let target_str = strip_verbatim_prefix(&target.target_path);

        let existed = match std::fs::symlink_metadata(&target.target_path) {
            Ok(smeta) => {
                let target_meta = std::fs::metadata(&target.target_path);
                if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
                    return Err(WpError::Validation(format!(
                        "backup target '{}' exists and is a directory",
                        target.target_path.display()
                    )));
                }
                if target_meta.is_err() {
                    return Err(WpError::Validation(format!(
                        "backup target '{}' is a dangling symlink or reparse point",
                        target.target_path.display()
                    )));
                }
                if is_reparse_or_symlink(&smeta) {
                    return Err(WpError::PathSafety(format!(
                        "backup target '{}' cannot be a symlink or reparse point",
                        target.target_path.display()
                    )));
                }
                true
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::NotFound
                    || target
                        .target_path
                        .parent()
                        .is_some_and(path_or_ancestor_is_non_dir) =>
            {
                false
            }
            Err(err) => return Err(err.into()),
        };

        if existed {
            let raw_bytes = std::fs::read(&target.target_path)?;
            let mut hasher = Sha256::new();
            hasher.update(&raw_bytes);
            let digest = hex::encode(hasher.finalize());

            let file_label = target
                .target_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("target");
            let safe_label: String = file_label
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let bak_path = backup_dir.join(format!("{idx:02}_{safe_label}.bak"));
            atomic_write_bytes(&bak_path, &raw_bytes)?;

            records.push(BackupRecord {
                row_id,
                client_str: target.client.clone(),
                target_str,
                bak_str: strip_verbatim_prefix(&bak_path),
                digest: Some(digest),
                existed_before: 1,
            });
        } else {
            records.push(BackupRecord {
                row_id,
                client_str: target.client.clone(),
                target_str,
                bak_str: String::new(),
                digest: None,
                existed_before: 0,
            });
        }
    }

    execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let db_res = (|| -> WpResult<()> {
        for rec in &records {
            conn.execute(
                "INSERT INTO sync_backups (
                    id, batch_id, client, operation, target_path, backup_path,
                    original_sha256, existed_before, rolled_back, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9)",
                params![
                    rec.row_id,
                    batch_id,
                    rec.client_str,
                    operation,
                    rec.target_str,
                    rec.bak_str,
                    rec.digest,
                    rec.existed_before,
                    created_at,
                ],
            )?;
        }
        Ok(())
    })();

    match db_res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            Ok(batch_id)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn rollback_batch(
    conn: &Connection,
    operation_filter: Option<&str>,
    requested_backup_id: Option<&str>,
) -> WpResult<SyncRollbackResponse> {
    let (resp, _) = rollback_batch_with_id(conn, operation_filter, requested_backup_id)?;
    Ok(resp)
}

pub fn rollback_batch_with_id(
    conn: &Connection,
    operation_filter: Option<&str>,
    requested_backup_id: Option<&str>,
) -> WpResult<(SyncRollbackResponse, String)> {
    let requested = match requested_backup_id {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(WpError::Validation(
                    "backup_id cannot be empty when provided".to_string(),
                ));
            }
            Some(trimmed)
        }
        None => None,
    };

    let target_batch_id: String = match requested {
        Some(bid) => {
            let found: Option<String> = conn
                .query_row(
                    "SELECT COALESCE(batch_id, id)
                     FROM sync_backups
                     WHERE (batch_id = ?1 OR id = ?1)
                       AND (?2 IS NULL OR operation = ?2)
                       AND rolled_back = 0
                     ORDER BY created_at DESC, rowid DESC
                     LIMIT 1",
                    params![bid, operation_filter],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = found {
                id
            } else {
                let any_exists: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sync_backups
                     WHERE (batch_id = ?1 OR id = ?1)
                       AND (?2 IS NULL OR operation = ?2)",
                    params![bid, operation_filter],
                    |r| r.get(0),
                )?;
                if any_exists > 0 {
                    return Err(WpError::Conflict(format!(
                        "backup '{bid}' has already been rolled back"
                    )));
                }
                return Err(WpError::NotFound(format!("backup '{bid}' not found")));
            }
        }
        None => {
            let found: Option<String> = conn
                .query_row(
                    "SELECT COALESCE(batch_id, id)
                     FROM sync_backups
                     WHERE rolled_back = 0
                       AND (?1 IS NULL OR operation = ?1)
                     ORDER BY created_at DESC, rowid DESC
                     LIMIT 1",
                    params![operation_filter],
                    |r| r.get(0),
                )
                .optional()?;
            found.ok_or_else(|| {
                WpError::NotFound("no pending backup available to rollback".to_string())
            })?
        }
    };

    let mut stmt = conn.prepare(
        "SELECT id, target_path, backup_path, original_sha256, existed_before
         FROM sync_backups
         WHERE COALESCE(batch_id, id) = ?1 AND rolled_back = 0
         ORDER BY rowid DESC",
    )?;
    let rows: Vec<(String, String, String, Option<String>, i64)> = stmt
        .query_map([&target_batch_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    if rows.is_empty() {
        return Err(WpError::NotFound(format!(
            "no un-rolled-back entries for backup '{target_batch_id}'"
        )));
    }

    // Pre-validate all target paths and backup files before mutating disk
    let mut verified_bytes: Vec<Option<Vec<u8>>> = Vec::with_capacity(rows.len());
    for (_, target_str, backup_str, orig_sha, existed_before) in &rows {
        let target_path = Path::new(target_str);
        if is_protected_xdt_target(target_path) {
            return Err(WpError::PathSafety(format!(
                "refusing to rollback protected file '{}'",
                target_path.display()
            )));
        }
        validate_rollback_target_path(target_path, *existed_before != 0)?;

        if *existed_before != 0 {
            let bak_path = Path::new(backup_str);
            if !bak_path.is_file() {
                return Err(WpError::Integrity(format!(
                    "backup file missing for '{}': '{}'",
                    target_path.display(),
                    bak_path.display()
                )));
            }
            let bytes = std::fs::read(bak_path)?;
            if let Some(expected_sha) = orig_sha {
                let mut hasher = Sha256::new();
                hasher.update(&bytes);
                let actual = hex::encode(hasher.finalize());
                if &actual != expected_sha {
                    return Err(WpError::Integrity(format!(
                        "backup checksum mismatch for '{}'",
                        bak_path.display()
                    )));
                }
            }
            verified_bytes.push(Some(bytes));
        } else {
            verified_bytes.push(None);
        }
    }

    let mut restored_files = Vec::with_capacity(rows.len());
    for ((_, target_str, _, _, _), maybe_bytes) in rows.iter().zip(verified_bytes.iter()) {
        let target_path = Path::new(target_str);
        if let Some(bytes) = maybe_bytes {
            atomic_write_bytes(target_path, bytes)?;
        } else if std::fs::symlink_metadata(target_path).is_ok() {
            std::fs::remove_file(target_path)?;
        }
        restored_files.push(target_str.clone());
    }

    execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let mark_res = (|| -> WpResult<()> {
        conn.execute(
            "UPDATE sync_backups SET rolled_back = 1 WHERE COALESCE(batch_id, id) = ?1",
            [&target_batch_id],
        )?;
        Ok(())
    })();
    match mark_res {
        Ok(()) => conn.execute_batch("COMMIT;")?,
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(err);
        }
    }

    Ok((SyncRollbackResponse { restored_files }, target_batch_id))
}

fn validate_rollback_target_path(target_path: &Path, will_write: bool) -> WpResult<()> {
    if will_write {
        if let Some(parent) = target_path.parent() {
            if path_or_ancestor_is_non_dir(parent) {
                return Err(WpError::Validation(format!(
                    "rollback target parent '{}' points to an existing non-directory path",
                    parent.display()
                )));
            }
        }
    }
    if let Ok(smeta) = std::fs::symlink_metadata(target_path) {
        let target_meta = std::fs::metadata(target_path);
        if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
            return Err(WpError::Validation(format!(
                "rollback target '{}' exists and is a directory",
                target_path.display()
            )));
        }
        if will_write && target_meta.is_err() {
            return Err(WpError::Validation(format!(
                "rollback target '{}' is a dangling symlink or reparse point",
                target_path.display()
            )));
        }
        if is_reparse_or_symlink(&smeta) {
            return Err(WpError::PathSafety(format!(
                "rollback target '{}' cannot be a symlink or reparse point",
                target_path.display()
            )));
        }
    }
    Ok(())
}

/// Best-effort rollback of only the first `written_count` targets in a batch after a mid-write
/// failure, without aborting earlier restores if one target fails.
pub fn rollback_partial_batch(
    conn: &Connection,
    batch_id: &str,
    written_count: usize,
) -> WpResult<SyncRollbackResponse> {
    let mut stmt = conn.prepare(
        "SELECT id, target_path, backup_path, original_sha256, existed_before
         FROM sync_backups
         WHERE COALESCE(batch_id, id) = ?1 AND rolled_back = 0
         ORDER BY rowid ASC",
    )?;
    let rows: Vec<(String, String, String, Option<String>, i64)> = stmt
        .query_map([batch_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    if rows.is_empty() {
        return Ok(SyncRollbackResponse {
            restored_files: Vec::new(),
        });
    }

    let split_idx = written_count.min(rows.len());
    let written_rows = &rows[..split_idx];
    let unwritten_rows = &rows[split_idx..];

    let mut restored_files = Vec::new();
    let mut rolled_back_ids: Vec<&str> = Vec::new();
    let mut first_err: Option<WpError> = None;

    for (row_id, target_str, backup_str, orig_sha, existed_before) in written_rows.iter().rev() {
        let res = (|| -> WpResult<()> {
            let target_path = Path::new(target_str);
            if is_protected_xdt_target(target_path) {
                return Err(WpError::PathSafety(format!(
                    "refusing to rollback protected file '{}'",
                    target_path.display()
                )));
            }
            validate_rollback_target_path(target_path, *existed_before != 0)?;

            if *existed_before != 0 {
                let bak_path = Path::new(backup_str);
                if !bak_path.is_file() {
                    return Err(WpError::Integrity(format!(
                        "backup file missing for '{}': '{}'",
                        target_path.display(),
                        bak_path.display()
                    )));
                }
                let bytes = std::fs::read(bak_path)?;
                if let Some(expected_sha) = orig_sha {
                    let mut hasher = Sha256::new();
                    hasher.update(&bytes);
                    let actual = hex::encode(hasher.finalize());
                    if &actual != expected_sha {
                        return Err(WpError::Integrity(format!(
                            "backup checksum mismatch for '{}'",
                            bak_path.display()
                        )));
                    }
                }
                atomic_write_bytes(target_path, &bytes)?;
            } else if std::fs::symlink_metadata(target_path).is_ok() {
                std::fs::remove_file(target_path)?;
            }
            Ok(())
        })();

        match res {
            Ok(()) => {
                restored_files.push(target_str.clone());
                rolled_back_ids.push(row_id.as_str());
            }
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }

    // Targets after the failure point were never modified on disk.
    for (row_id, _, _, _, _) in unwritten_rows {
        rolled_back_ids.push(row_id.as_str());
    }

    if !rolled_back_ids.is_empty() && execute_batch_with_retry(conn, "BEGIN IMMEDIATE;").is_ok() {
        let mark_res = (|| -> WpResult<()> {
            for row_id in &rolled_back_ids {
                conn.execute(
                    "UPDATE sync_backups SET rolled_back = 1 WHERE id = ?1",
                    [row_id],
                )?;
            }
            Ok(())
        })();
        if mark_res.is_ok() {
            let _ = conn.execute_batch("COMMIT;");
        } else {
            let _ = conn.execute_batch("ROLLBACK;");
        }
    }

    if let Some(err) = first_err {
        Err(err)
    } else {
        Ok(SyncRollbackResponse { restored_files })
    }
}

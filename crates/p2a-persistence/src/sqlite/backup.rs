//! SQLite integrity verification and atomic `VACUUM INTO` hot-backup operations.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{params, Connection};

use crate::error::{persistence_error_codes, PersistenceError};

use super::{SqliteDbHandle, SqliteRepository};

static BACKUP_NONCE: AtomicU64 = AtomicU64::new(0);

pub(super) fn vacuum_into_atomic(conn: &Connection, dest: &Path) -> Result<(), PersistenceError> {
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| {
                PersistenceError::coded(
                    persistence_error_codes::IO_FAILED,
                    format!("failed creating backup directory: {err}"),
                )
            })?;
        }
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("backup.sqlite");
    let seq = BACKUP_NONCE.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));
    let _ = fs::remove_file(&tmp);

    let tmp_str = tmp.to_str().ok_or_else(|| {
        PersistenceError::coded(
            persistence_error_codes::IO_FAILED,
            "SQLite backup path contains invalid UTF-8",
        )
    })?;
    if let Err(err) = conn.execute("VACUUM INTO ?1", params![tmp_str]) {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    if let Err(err) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(dest);
        if let Err(err2) = fs::rename(&tmp, dest) {
            let _ = fs::remove_file(&tmp);
            return Err(PersistenceError::coded(
                persistence_error_codes::IO_FAILED,
                format!(
                    "failed committing SQLite backup '{}': {err} / {err2}",
                    dest.display()
                ),
            ));
        }
    }
    Ok(())
}

impl SqliteDbHandle {
    /// Runs `PRAGMA quick_check` to verify database integrity after recovery (Refactor R4).
    pub fn verify_integrity(&self) -> Result<(), PersistenceError> {
        let status: String = self
            .with_read_conn(|conn| {
                conn.query_row("PRAGMA quick_check", [], |row| row.get(0))
                    .map_err(PersistenceError::from)
            })
            .map_err(|e| {
                PersistenceError::coded(persistence_error_codes::DB_OPEN_FAILED, e.message)
            })?;
        if status.eq_ignore_ascii_case("ok") {
            Ok(())
        } else {
            Err(PersistenceError::coded(
                persistence_error_codes::DB_OPEN_FAILED,
                format!("SQLite integrity check failed: {status}"),
            ))
        }
    }

    /// Checkpoints all pending WAL frames into the main database file and truncates the WAL (`PRAGMA wal_checkpoint(TRUNCATE)`).
    /// Used before graceful process restart/self-update so 100% of state is synced before handles close (`v0.2.0`).
    pub fn checkpoint_wal_truncate(&self) -> Result<(), PersistenceError> {
        if self.db_path().is_none() {
            return Ok(());
        }
        let guard = self.lock_conn()?;
        guard.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Creates a transactionally consistent hot backup via `VACUUM INTO` + atomic rename (`CORE-P1-2`).
    pub fn create_backup(&self, backup_path: &Path) -> Result<PathBuf, PersistenceError> {
        if self.db_path().is_none() {
            return Err(PersistenceError::coded(
                persistence_error_codes::IO_FAILED,
                "cannot back up an in-memory SQLite database to disk",
            ));
        }
        let guard = self.lock_conn()?;
        vacuum_into_atomic(&guard, backup_path)?;
        Ok(backup_path.to_path_buf())
    }
}

impl SqliteRepository {
    /// Checkpoints all pending WAL frames into the main database file and truncates the WAL (`PRAGMA wal_checkpoint(TRUNCATE)`).
    pub fn checkpoint_wal_truncate(&self) -> Result<(), PersistenceError> {
        self.db.checkpoint_wal_truncate()
    }

    /// Runs `PRAGMA quick_check` to verify database integrity after recovery (Refactor R4).
    pub fn verify_integrity(&self) -> Result<(), PersistenceError> {
        self.db.verify_integrity()
    }

    /// Creates a transactionally consistent hot backup via `VACUUM INTO` + atomic rename (`CORE-P1-2`).
    pub fn create_backup(&self, backup_path: &Path) -> Result<PathBuf, PersistenceError> {
        self.db.create_backup(backup_path)
    }
}

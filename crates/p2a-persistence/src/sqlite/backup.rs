//! SQLite integrity verification and WAL-checkpointed backup operations.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{persistence_error_codes, PersistenceError};

use super::SqliteRepository;

impl SqliteRepository {
    /// Runs `PRAGMA quick_check` to verify database integrity after recovery (Refactor R4).
    pub fn verify_integrity(&self) -> Result<(), PersistenceError> {
        let guard = self.lock_conn()?;
        let status: String = guard.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if status.eq_ignore_ascii_case("ok") {
            Ok(())
        } else {
            Err(PersistenceError::coded(
                persistence_error_codes::DB_OPEN_FAILED,
                format!("SQLite integrity check failed: {status}"),
            ))
        }
    }

    /// Creates a flushed WAL-checkpointed backup copy of an on-disk database (Refactor R4).
    pub fn create_backup(&self, backup_path: &Path) -> Result<PathBuf, PersistenceError> {
        let Some(ref src) = self.db_path else {
            return Err(PersistenceError::coded(
                persistence_error_codes::IO_FAILED,
                "cannot back up an in-memory SQLite database to disk",
            ));
        };
        let guard = self.lock_conn()?;
        guard.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        if let Some(parent) = backup_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|err| {
                    PersistenceError::coded(
                        persistence_error_codes::IO_FAILED,
                        format!("failed creating backup directory: {err}"),
                    )
                })?;
            }
        }
        fs::copy(src, backup_path).map_err(|err| {
            PersistenceError::coded(
                persistence_error_codes::IO_FAILED,
                format!("failed copying SQLite backup: {err}"),
            )
        })?;
        Ok(backup_path.to_path_buf())
    }
}

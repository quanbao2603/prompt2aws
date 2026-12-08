//! Local-first SQLite repository implementing `DocumentRepository`, `VersionRepository`,
//! `AuditLogPort`, and `RuntimeRunRepository` with WAL mode, backup-before-migrate,
//! future-version rejection, transactional CAS, and secret redaction (`AGENTS.md` §16.0).

mod audit;
mod backup;
mod chat;
mod documents;
mod documents_commits;
mod drift_intents;
mod history_cursor;
mod migrations;
mod model_profiles;
mod runs;
mod runs_queries;
mod versions;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

pub use migrations::CURRENT_DB_MIGRATION_VERSION;
pub use p2a_ports::DocumentVersionRecord;
use p2a_ports::PortError;
use p2a_schema::{
    canonicalize_document, check_document_limits, fingerprint_full, fingerprint_topology,
    to_canonical_json, ArchitectureDocument, DocumentLimits,
};
use rusqlite::{Connection, OpenFlags};

use crate::error::{persistence_error_codes, PersistenceError};
use migrations::{configure_pragmas, run_migrations};

/// Canonicalized document paired with its deterministic fingerprints and serialized JSON.
pub(super) struct PreparedDocument {
    pub canonical: ArchitectureDocument,
    pub topo_fp: String,
    pub full_fp: String,
    pub json: String,
}

/// Thread-safe local SQLite repository (designed to be called via `spawn_blocking` from async handlers).
pub struct SqliteRepository {
    pub(super) conn: Mutex<Connection>,
    pub(super) db_path: Option<PathBuf>,
}

impl std::fmt::Debug for SqliteRepository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteRepository")
            .field("db_path", &self.db_path)
            .finish()
    }
}

impl SqliteRepository {
    /// Opens or creates a SQLite database file, configures WAL + `foreign_keys=ON`,
    /// creates a backup before applying pending migrations, and verifies migration versions.
    pub fn open(path: &Path) -> Result<Self, PersistenceError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|err| {
                    PersistenceError::coded(
                        persistence_error_codes::IO_FAILED,
                        format!("failed creating DB directory '{}': {err}", parent.display()),
                    )
                })?;
            }
        }
        let existed = path.exists() && fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false);
        let conn = Connection::open(path)?;
        configure_pragmas(&conn)?;
        run_migrations(&conn, if existed { Some(path) } else { None })?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: Some(path.to_path_buf()),
        })
    }

    /// Opens an existing SQLite database strictly read-only (`SQLITE_OPEN_READ_ONLY`, NO `?immutable=1`
    /// so live WAL commits remain visible) without creating files/directories or running migrations.
    pub fn open_read_existing(path: &Path) -> Result<Self, PersistenceError> {
        if !path.is_file() {
            return Err(PersistenceError::coded(
                persistence_error_codes::NOT_FOUND,
                format!("SQLite database '{}' does not exist", path.display()),
            ));
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let ver = read_schema_version_only(&conn)?;
        if ver > CURRENT_DB_MIGRATION_VERSION {
            return Err(PersistenceError::coded(
                persistence_error_codes::FUTURE_MIGRATION,
                format!(
                    "database migration version {ver} is newer than supported version {CURRENT_DB_MIGRATION_VERSION}; upgrade prompt2aws"
                ),
            ));
        }
        if ver < CURRENT_DB_MIGRATION_VERSION {
            return Err(PersistenceError::coded(
                persistence_error_codes::MIGRATION_REQUIRED,
                format!(
                    "database schema version {ver} requires migration to v{CURRENT_DB_MIGRATION_VERSION}"
                ),
            ));
        }
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: Some(path.to_path_buf()),
        })
    }

    /// Probes the schema version of an existing SQLite database strictly read-only without
    /// modifying the file or requiring version == `CURRENT_DB_MIGRATION_VERSION`.
    pub fn probe_schema_version_read_only(path: &Path) -> Result<i64, PersistenceError> {
        if !path.is_file() {
            return Err(PersistenceError::coded(
                persistence_error_codes::NOT_FOUND,
                format!("SQLite database '{}' does not exist", path.display()),
            ));
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        read_schema_version_only(&conn)
    }

    /// Opens an ephemeral in-memory SQLite database (for fast isolated tests).
    pub fn open_in_memory() -> Result<Self, PersistenceError> {
        let conn = Connection::open_in_memory()?;
        configure_pragmas(&conn)?;
        run_migrations(&conn, None)?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: None,
        })
    }

    /// Returns the currently applied maximum schema migration version.
    pub fn migration_version(&self) -> Result<i64, PersistenceError> {
        let guard = self.lock_conn()?;
        let ver: Option<i64> =
            guard.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })?;
        Ok(ver.unwrap_or(0))
    }

    /// Executes raw SQL batch against `path` for external crate integration tests (e.g., seeding legacy v4/v5 DBs).
    #[doc(hidden)]
    pub fn seed_sql_batch_for_test(path: &Path, sql: &str) -> Result<(), PersistenceError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(sql)?;
        Ok(())
    }

    pub(super) fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, PersistenceError> {
        self.conn.lock().map_err(|_| {
            PersistenceError::coded(
                persistence_error_codes::DB_OPEN_FAILED,
                "SQLite repository mutex poisoned",
            )
        })
    }

    /// Executes `op` inside a single `BEGIN IMMEDIATE ... COMMIT` transaction, rolling back
    /// cleanly on any error.
    pub(super) fn with_immediate_tx<T, F>(&self, op: F) -> Result<T, PortError>
    where
        F: FnOnce(&Connection) -> Result<T, PersistenceError>,
    {
        let guard = self.lock_conn().map_err(PortError::from)?;
        guard
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        match op(&guard) {
            Ok(outcome) => {
                guard
                    .execute_batch("COMMIT;")
                    .map_err(PersistenceError::from)
                    .map_err(PortError::from)?;
                Ok(outcome)
            }
            Err(err) => {
                let _ = guard.execute_batch("ROLLBACK;");
                Err(PortError::from(err))
            }
        }
    }
}

pub(super) fn read_schema_version_only(conn: &Connection) -> Result<i64, PersistenceError> {
    let has_table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_migrations')",
        [],
        |row| row.get(0),
    )?;
    if !has_table {
        return Ok(0);
    }
    let ver: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;
    Ok(ver)
}

pub(super) fn prepare_document(
    doc: &ArchitectureDocument,
) -> Result<PreparedDocument, PersistenceError> {
    let canonical = canonicalize_document(doc);
    if let Err(err) = check_document_limits(&canonical, DocumentLimits::default()) {
        return Err(PersistenceError::size_limit(err.to_string()));
    }
    let topo_fp = fingerprint_topology(&canonical).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::SERIALIZATION_FAILED,
            err.to_string(),
        )
    })?;
    let full_fp = fingerprint_full(&canonical).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::SERIALIZATION_FAILED,
            err.to_string(),
        )
    })?;
    let json = to_canonical_json(&canonical).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::SERIALIZATION_FAILED,
            err.to_string(),
        )
    })?;
    Ok(PreparedDocument {
        canonical,
        topo_fp,
        full_fp,
        json,
    })
}

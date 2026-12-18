//! Local-first SQLite persistence (`SqliteDbHandle`, narrow per-port repos, and composite
//! `SqliteRepository`) with WAL mode, backup-before-migrate, future-version rejection,
//! transactional CAS, and secret redaction (`AGENTS.md` §16.0, `ADR-023`).

mod audit;
mod backup;
mod chat;
mod composite;
mod documents;
mod documents_commits;
mod drift_intents;
mod history_cursor;
mod migrations;
mod model_profiles;
mod pricing_cache;
mod read_pool;
mod runs;
mod versions;
mod watermark;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub use audit::SqliteAuditRepo;
pub use chat::SqliteChatRepo;
pub use documents::SqliteDocumentRepo;
pub use drift_intents::SqliteDriftIntentRepo;
pub use migrations::CURRENT_DB_MIGRATION_VERSION;
pub use model_profiles::SqliteModelProfileRepo;
pub use p2a_ports::DocumentVersionRecord;
use p2a_ports::PortError;
use p2a_schema::{
    canonicalize_document, check_document_limits, fingerprint_full, fingerprint_topology,
    to_canonical_json, ArchitectureDocument, DocumentLimits,
};
pub use pricing_cache::SqlitePricingQuoteCacheRepo;
pub use runs::{ProposalCleanupOptions, SqliteProposalRepo};
use rusqlite::{Connection, OpenFlags};
pub use versions::SqliteVersionRepo;
pub use watermark::SqliteWatermarkRepo;

use crate::error::{persistence_error_codes, PersistenceError};
use migrations::{configure_pragmas, run_migrations};
use read_pool::ReadOnlyPool;

const READER_POOL_SIZE: usize = 3;

/// Canonicalized document paired with its deterministic fingerprints and serialized JSON.
pub(super) struct PreparedDocument {
    pub canonical: ArchitectureDocument,
    pub topo_fp: String,
    pub full_fp: String,
    pub json: String,
}

struct SqliteDbInner {
    readers: Option<ReadOnlyPool>,
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
    local_write_epoch: AtomicU64,
}

/// Thread-safe shared SQLite handle (`Arc<Mutex<Connection>>` writer + WAL `ReadOnlyPool`)
/// shared across all narrow per-port repository structs (`ADR-023`).
#[derive(Clone)]
pub struct SqliteDbHandle {
    inner: Arc<SqliteDbInner>,
}

impl std::fmt::Debug for SqliteDbHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteDbHandle")
            .field("db_path", &self.inner.db_path)
            .finish()
    }
}

impl SqliteDbHandle {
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
        let readers = Some(ReadOnlyPool::open(path, READER_POOL_SIZE)?);
        Ok(Self {
            inner: Arc::new(SqliteDbInner {
                readers,
                conn: Mutex::new(conn),
                db_path: Some(path.to_path_buf()),
                local_write_epoch: AtomicU64::new(0),
            }),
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
             PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -16000;",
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
        let readers = Some(ReadOnlyPool::open(path, READER_POOL_SIZE)?);
        Ok(Self {
            inner: Arc::new(SqliteDbInner {
                readers,
                conn: Mutex::new(conn),
                db_path: Some(path.to_path_buf()),
                local_write_epoch: AtomicU64::new(0),
            }),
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
            inner: Arc::new(SqliteDbInner {
                readers: None,
                conn: Mutex::new(conn),
                db_path: None,
                local_write_epoch: AtomicU64::new(0),
            }),
        })
    }

    /// Returns the currently applied maximum schema migration version.
    pub fn migration_version(&self) -> Result<i64, PersistenceError> {
        self.with_read_conn(|conn| {
            let ver: Option<i64> =
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                    row.get(0)
                })?;
            Ok::<_, PersistenceError>(ver.unwrap_or(0))
        })
        .map_err(|e| PersistenceError::coded(persistence_error_codes::DB_OPEN_FAILED, e.message))
    }

    /// Executes raw SQL batch against `path` for external crate integration tests (e.g., seeding legacy v4/v5 DBs).
    #[doc(hidden)]
    pub fn seed_sql_batch_for_test(path: &Path, sql: &str) -> Result<(), PersistenceError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(sql)?;
        Ok(())
    }

    pub(super) fn db_path(&self) -> Option<&PathBuf> {
        self.inner.db_path.as_ref()
    }

    pub(super) fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, PersistenceError> {
        self.inner.conn.lock().map_err(|_| {
            PersistenceError::coded(
                persistence_error_codes::DB_OPEN_FAILED,
                "SQLite repository mutex poisoned",
            )
        })
    }

    pub(super) fn with_read_conn<T, E, F>(&self, op: F) -> Result<T, PortError>
    where
        E: Into<PortError>,
        F: FnOnce(&Connection) -> Result<T, E>,
    {
        if let Some(ref pool) = self.inner.readers {
            let guard = pool.acquire().map_err(PortError::from)?;
            op(&guard).map_err(Into::into)
        } else {
            let guard = self.lock_conn().map_err(PortError::from)?;
            op(&guard).map_err(Into::into)
        }
    }

    pub(super) fn with_write_conn<T, F>(&self, op: F) -> Result<T, PortError>
    where
        F: FnOnce(&Connection) -> Result<T, PersistenceError>,
    {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let res = op(&guard).map_err(PortError::from)?;
        self.inner.local_write_epoch.fetch_add(1, Ordering::Release);
        Ok(res)
    }

    /// Executes `op` inside a single `BEGIN IMMEDIATE ... COMMIT` transaction, rolling back
    /// cleanly on any error and bumping `local_write_epoch` on commit (`M-P1-4`).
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
                self.inner.local_write_epoch.fetch_add(1, Ordering::Release);
                Ok(outcome)
            }
            Err(err) => {
                let _ = guard.execute_batch("ROLLBACK;");
                Err(PortError::from(err))
            }
        }
    }

    pub(super) fn workspace_change_watermark(&self) -> Result<(u64, u64), PortError> {
        let data_ver: i64 = if let Some(ref pool) = self.inner.readers {
            let guard = pool.primary().map_err(PortError::from)?;
            guard
                .query_row("PRAGMA data_version", [], |row| row.get(0))
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?
        } else {
            let guard = self.lock_conn().map_err(PortError::from)?;
            guard
                .query_row("PRAGMA data_version", [], |row| row.get(0))
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?
        };
        let epoch = self.inner.local_write_epoch.load(Ordering::Acquire);
        Ok((u64::try_from(data_ver).unwrap_or(0), epoch))
    }
}

/// Thin composite wrapper over [`SqliteDbHandle`] exposing cohesive narrow repositories
/// (`documents()`, `versions()`, `proposals()`, `audit()`, `chat()`, `model_profiles()`,
/// `drift_intents()`, `watermark()`) while keeping legacy/test delegation intact (`ADR-023`).
#[derive(Debug, Clone)]
pub struct SqliteRepository {
    db: SqliteDbHandle,
}

impl SqliteRepository {
    /// Wraps an existing shared [`SqliteDbHandle`].
    pub fn from_handle(db: SqliteDbHandle) -> Self {
        Self { db }
    }

    /// Returns the underlying shared [`SqliteDbHandle`].
    pub fn handle(&self) -> &SqliteDbHandle {
        &self.db
    }

    pub fn open(path: &Path) -> Result<Self, PersistenceError> {
        Ok(Self::from_handle(SqliteDbHandle::open(path)?))
    }

    pub fn open_read_existing(path: &Path) -> Result<Self, PersistenceError> {
        Ok(Self::from_handle(SqliteDbHandle::open_read_existing(path)?))
    }

    pub fn probe_schema_version_read_only(path: &Path) -> Result<i64, PersistenceError> {
        SqliteDbHandle::probe_schema_version_read_only(path)
    }

    pub fn open_in_memory() -> Result<Self, PersistenceError> {
        Ok(Self::from_handle(SqliteDbHandle::open_in_memory()?))
    }

    pub fn migration_version(&self) -> Result<i64, PersistenceError> {
        self.db.migration_version()
    }

    #[doc(hidden)]
    pub fn seed_sql_batch_for_test(path: &Path, sql: &str) -> Result<(), PersistenceError> {
        SqliteDbHandle::seed_sql_batch_for_test(path, sql)
    }

    pub fn documents(&self) -> SqliteDocumentRepo {
        SqliteDocumentRepo::new(self.db.clone())
    }

    pub fn versions(&self) -> SqliteVersionRepo {
        SqliteVersionRepo::new(self.db.clone())
    }

    pub fn proposals(&self) -> SqliteProposalRepo {
        SqliteProposalRepo::new(self.db.clone())
    }

    pub fn audit(&self) -> SqliteAuditRepo {
        SqliteAuditRepo::new(self.db.clone())
    }

    pub fn chat(&self) -> SqliteChatRepo {
        SqliteChatRepo::new(self.db.clone())
    }

    pub fn model_profiles(&self) -> SqliteModelProfileRepo {
        SqliteModelProfileRepo::new(self.db.clone())
    }

    pub fn pricing_cache(&self) -> SqlitePricingQuoteCacheRepo {
        SqlitePricingQuoteCacheRepo::new(self.db.clone())
    }

    pub fn drift_intents(&self) -> SqliteDriftIntentRepo {
        SqliteDriftIntentRepo::new(self.db.clone())
    }

    pub fn watermark(&self) -> SqliteWatermarkRepo {
        SqliteWatermarkRepo::new(self.db.clone())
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

//! Local-first SQLite repository implementing `DocumentRepository`, `VersionRepository`,
//! `AuditLogPort`, and `RuntimeRunRepository` with WAL mode, backup-before-migrate,
//! future-version rejection, transactional CAS, and secret redaction (`AGENTS.md` §16.0).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use p2a_ports::{
    AuditEventRecord, AuditLogPort, DocumentRepository, DocumentSummary, DocumentVersionSnapshot,
    DocumentVersionSummary, PortError, RuntimeRunRecord, RuntimeRunRepository, VersionRepository,
};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, parse_json, to_canonical_json,
    ArchitectureDocument,
};
use p2a_security::Redactor;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::error::{persistence_error_codes, PersistenceError};

pub const CURRENT_DB_MIGRATION_VERSION: i64 = 1;
const MIGRATION_0001_SQL: &str = include_str!("../migrations/0001_init.sql");

/// Thread-safe local SQLite repository (designed to be called via `spawn_blocking` from async handlers).
pub struct SqliteRepository {
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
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
        let _ = guard.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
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

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, PersistenceError> {
        self.conn.lock().map_err(|_| {
            PersistenceError::coded(
                persistence_error_codes::DB_OPEN_FAILED,
                "SQLite repository mutex poisoned",
            )
        })
    }
}

fn configure_pragmas(conn: &Connection) -> Result<(), PersistenceError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;",
    )?;
    Ok(())
}

fn run_migrations(conn: &Connection, existing_file: Option<&Path>) -> Result<(), PersistenceError> {
    // Check if schema_migrations table already exists to inspect current version.
    let has_table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_migrations')",
        [],
        |row| row.get(0),
    )?;

    let current_ver: i64 = if has_table {
        conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?
    } else {
        0
    };

    if current_ver > CURRENT_DB_MIGRATION_VERSION {
        return Err(PersistenceError::coded(
            persistence_error_codes::FUTURE_MIGRATION,
            format!(
                "database migration version {current_ver} is newer than supported version {CURRENT_DB_MIGRATION_VERSION}; upgrade prompt2aws"
            ),
        ));
    }

    if current_ver < CURRENT_DB_MIGRATION_VERSION {
        // Backup-before-migrate policy when upgrading an existing on-disk database.
        if let Some(path) = existing_file {
            let backup =
                path.with_extension(format!("sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION}"));
            let _ = fs::copy(path, backup);
        }

        let checksum = hex::encode(Sha256::digest(MIGRATION_0001_SQL.as_bytes()));
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let apply_res = (|| -> Result<(), PersistenceError> {
            conn.execute_batch(MIGRATION_0001_SQL)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![CURRENT_DB_MIGRATION_VERSION, checksum, 0i64],
            )?;
            Ok(())
        })();
        match apply_res {
            Ok(()) => conn.execute_batch("COMMIT;")?,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        }
    }

    Ok(())
}

fn doc_fingerprints(
    doc: &ArchitectureDocument,
) -> Result<(ArchitectureDocument, String, String, String), PersistenceError> {
    let canonical = canonicalize_document(doc);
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
    Ok((canonical, topo_fp, full_fp, json))
}

fn version_id_hash(doc_id: &str, rev: u64, full_fp: &str, created_at: u64) -> String {
    let mut h = Sha256::new();
    h.update(doc_id.as_bytes());
    h.update(b"|");
    h.update(rev.to_string().as_bytes());
    h.update(b"|");
    h.update(full_fp.as_bytes());
    h.update(b"|");
    h.update(created_at.to_string().as_bytes());
    let hex_str = hex::encode(h.finalize());
    let short: String = hex_str.chars().take(16).collect();
    format!("ver_{rev}_{short}")
}

impl DocumentRepository for SqliteRepository {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let raw: Option<String> = guard
            .query_row(
                "SELECT canonical_json FROM documents WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        match raw {
            Some(json) => {
                let doc = parse_json(&json).map_err(|err| {
                    PortError::from(PersistenceError::coded(
                        persistence_error_codes::SERIALIZATION_FAILED,
                        err.to_string(),
                    ))
                })?;
                Ok(Some(doc))
            }
            None => Ok(None),
        }
    }

    fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let (canonical, topo_fp, full_fp, json) = doc_fingerprints(doc).map_err(PortError::from)?;
        let guard = self.lock_conn().map_err(PortError::from)?;

        guard
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        let result = (|| -> Result<DocumentSummary, PersistenceError> {
            let existing_rev: Option<i64> = guard
                .query_row(
                    "SELECT document_revision FROM documents WHERE id = ?1",
                    params![&canonical.meta.id],
                    |row| row.get(0),
                )
                .optional()?;

            match (expected_revision, existing_rev) {
                (None, Some(cur)) => {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::CONFLICT,
                        format!(
                            "document '{}' already exists at revision {cur}",
                            canonical.meta.id
                        ),
                    ));
                }
                (Some(expected), None) => {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::CONFLICT,
                        format!(
                            "document '{}' does not exist (expected revision {expected})",
                            canonical.meta.id
                        ),
                    ));
                }
                (Some(expected), Some(actual)) if actual as u64 != expected => {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::CONFLICT,
                        format!(
                            "optimistic concurrency conflict on '{}': expected revision {expected}, actual {actual}",
                            canonical.meta.id
                        ),
                    ));
                }
                _ => {}
            }

            guard.execute(
                "INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                   title = excluded.title,
                   schema_version = excluded.schema_version,
                   spec_revision = excluded.spec_revision,
                   document_revision = excluded.document_revision,
                   topology_fp = excluded.topology_fp,
                   full_fp = excluded.full_fp,
                   canonical_json = excluded.canonical_json,
                   updated_at = excluded.updated_at",
                params![
                    &canonical.meta.id,
                    &canonical.meta.title,
                    i64::from(canonical.schema_version),
                    &canonical.spec_revision,
                    canonical.document_revision as i64,
                    &topo_fp,
                    &full_fp,
                    &json,
                    updated_at_epoch_secs as i64,
                ],
            )?;

            Ok(DocumentSummary {
                id: canonical.meta.id.clone(),
                title: canonical.meta.title.clone(),
                schema_version: canonical.schema_version,
                spec_revision: canonical.spec_revision.clone(),
                document_revision: canonical.document_revision,
                topology_fingerprint: topo_fp,
                full_fingerprint: full_fp,
                updated_at_epoch_secs,
            })
        })();

        match result {
            Ok(summary) => {
                guard
                    .execute_batch("COMMIT;")
                    .map_err(PersistenceError::from)
                    .map_err(PortError::from)?;
                Ok(summary)
            }
            Err(err) => {
                let _ = guard.execute_batch("ROLLBACK;");
                Err(PortError::from(err))
            }
        }
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut stmt = guard
            .prepare(
                "SELECT id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, updated_at
                 FROM documents ORDER BY updated_at DESC, id ASC",
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        let rows = stmt
            .query_map([], |row| {
                Ok(DocumentSummary {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    schema_version: u32::try_from(row.get::<_, i64>(2)?).unwrap_or(1),
                    spec_revision: row.get(3)?,
                    document_revision: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    topology_fingerprint: row.get(5)?,
                    full_fingerprint: row.get(6)?,
                    updated_at_epoch_secs: u64::try_from(row.get::<_, i64>(7)?).unwrap_or(0),
                })
            })
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(
                row.map_err(PersistenceError::from)
                    .map_err(PortError::from)?,
            );
        }
        Ok(out)
    }

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let affected = guard
            .execute(
                "DELETE FROM documents WHERE id = ?1 AND document_revision = ?2",
                params![id, expected_revision as i64],
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        if affected == 0 {
            return Err(PortError::conflict(format!(
                "document '{id}' missing or revision != {expected_revision}"
            )));
        }
        Ok(())
    }
}

impl VersionRepository for SqliteRepository {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        let (canonical, topo_fp, full_fp, json) = doc_fingerprints(doc).map_err(PortError::from)?;
        let version_id = version_id_hash(
            &canonical.meta.id,
            canonical.document_revision,
            &full_fp,
            created_at_epoch_secs,
        );
        let guard = self.lock_conn().map_err(PortError::from)?;
        guard
            .execute(
                "INSERT OR REPLACE INTO document_versions
                 (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    &version_id,
                    &canonical.meta.id,
                    canonical.document_revision as i64,
                    parent_version_id,
                    actor,
                    summary,
                    &topo_fp,
                    &full_fp,
                    &json,
                    created_at_epoch_secs as i64,
                ],
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        Ok(DocumentVersionSummary {
            version_id,
            document_id: canonical.meta.id,
            document_revision: canonical.document_revision,
            parent_version_id: parent_version_id.map(str::to_string),
            actor: actor.to_string(),
            summary: summary.to_string(),
            topology_fingerprint: topo_fp,
            full_fingerprint: full_fp,
            created_at_epoch_secs,
        })
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut stmt = guard
            .prepare(
                "SELECT version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, created_at
                 FROM document_versions WHERE document_id = ?1
                 ORDER BY document_revision DESC, created_at DESC, version_id DESC",
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        let rows = stmt
            .query_map(params![document_id], |row| {
                Ok(DocumentVersionSummary {
                    version_id: row.get(0)?,
                    document_id: row.get(1)?,
                    document_revision: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                    parent_version_id: row.get(3)?,
                    actor: row.get(4)?,
                    summary: row.get(5)?,
                    topology_fingerprint: row.get(6)?,
                    full_fingerprint: row.get(7)?,
                    created_at_epoch_secs: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
                })
            })
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
        }
        Ok(out)
    }

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let row: Option<(DocumentVersionSummary, String)> = guard
            .query_row(
                "SELECT version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, created_at, snapshot_json
                 FROM document_versions WHERE document_id = ?1 AND version_id = ?2",
                params![document_id, version_id],
                |row| {
                    Ok((
                        DocumentVersionSummary {
                            version_id: row.get(0)?,
                            document_id: row.get(1)?,
                            document_revision: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                            parent_version_id: row.get(3)?,
                            actor: row.get(4)?,
                            summary: row.get(5)?,
                            topology_fingerprint: row.get(6)?,
                            full_fingerprint: row.get(7)?,
                            created_at_epoch_secs: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
                        },
                        row.get::<_, String>(9)?,
                    ))
                },
            )
            .optional()
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        match row {
            Some((meta, json)) => {
                let document = parse_json(&json).map_err(|err| {
                    PortError::from(PersistenceError::coded(
                        persistence_error_codes::SERIALIZATION_FAILED,
                        err.to_string(),
                    ))
                })?;
                Ok(Some(DocumentVersionSnapshot { meta, document }))
            }
            None => Ok(None),
        }
    }

    fn restore_version(
        &self,
        expected_revision: u64,
        document_id: &str,
        version_id: &str,
        actor: &str,
        now_epoch_secs: u64,
    ) -> Result<(ArchitectureDocument, DocumentVersionSummary), PortError> {
        // Atomic single-transaction restore (Refactor R4): reads snapshot, verifies CAS
        // on `expected_revision`, updates `documents`, and appends the new head version
        // in one `BEGIN IMMEDIATE ... COMMIT` transaction so crashes leave zero half-state.
        let guard = self.lock_conn().map_err(PortError::from)?;
        guard
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        let tx_res =
            (|| -> Result<(ArchitectureDocument, DocumentVersionSummary), PersistenceError> {
                let snap_json: Option<String> = guard
                .query_row(
                    "SELECT snapshot_json FROM document_versions WHERE document_id = ?1 AND version_id = ?2",
                    params![document_id, version_id],
                    |row| row.get(0),
                )
                .optional()?;
                let Some(json) = snap_json else {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::NOT_FOUND,
                        format!("version '{version_id}' not found for document '{document_id}'"),
                    ));
                };
                let existing_rev: Option<i64> = guard
                    .query_row(
                        "SELECT document_revision FROM documents WHERE id = ?1",
                        params![document_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                match existing_rev {
                    Some(actual) if actual as u64 == expected_revision => {}
                    Some(actual) => {
                        return Err(PersistenceError::coded(
                        persistence_error_codes::CONFLICT,
                        format!(
                            "restore CAS conflict on '{document_id}': expected revision {expected_revision}, actual {actual}"
                        ),
                    ));
                    }
                    None => {
                        return Err(PersistenceError::coded(
                            persistence_error_codes::NOT_FOUND,
                            format!("document '{document_id}' not found"),
                        ));
                    }
                }

                let mut restored = parse_json(&json).map_err(|err| {
                    PersistenceError::coded(
                        persistence_error_codes::SERIALIZATION_FAILED,
                        err.to_string(),
                    )
                })?;
                restored.document_revision = expected_revision.saturating_add(1);
                let (canonical, topo_fp, full_fp, canonical_json) = doc_fingerprints(&restored)?;

                guard.execute(
                    "UPDATE documents SET
                   title = ?2,
                   schema_version = ?3,
                   spec_revision = ?4,
                   document_revision = ?5,
                   topology_fp = ?6,
                   full_fp = ?7,
                   canonical_json = ?8,
                   updated_at = ?9
                 WHERE id = ?1 AND document_revision = ?10",
                    params![
                        &canonical.meta.id,
                        &canonical.meta.title,
                        i64::from(canonical.schema_version),
                        &canonical.spec_revision,
                        canonical.document_revision as i64,
                        &topo_fp,
                        &full_fp,
                        &canonical_json,
                        now_epoch_secs as i64,
                        expected_revision as i64,
                    ],
                )?;

                let new_version_id = version_id_hash(
                    &canonical.meta.id,
                    canonical.document_revision,
                    &full_fp,
                    now_epoch_secs,
                );
                let summary_text = format!("Restored snapshot '{version_id}'");
                guard.execute(
                "INSERT OR REPLACE INTO document_versions
                 (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    &new_version_id,
                    &canonical.meta.id,
                    canonical.document_revision as i64,
                    Some(version_id),
                    actor,
                    &summary_text,
                    &topo_fp,
                    &full_fp,
                    &canonical_json,
                    now_epoch_secs as i64,
                ],
            )?;

                let ver_summary = DocumentVersionSummary {
                    version_id: new_version_id,
                    document_id: canonical.meta.id.clone(),
                    document_revision: canonical.document_revision,
                    parent_version_id: Some(version_id.to_string()),
                    actor: actor.to_string(),
                    summary: summary_text,
                    topology_fingerprint: topo_fp,
                    full_fingerprint: full_fp,
                    created_at_epoch_secs: now_epoch_secs,
                };
                Ok((canonical, ver_summary))
            })();

        match tx_res {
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

impl AuditLogPort for SqliteRepository {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        let redactor = Redactor::new();
        let mut details = event.details_redacted.clone();
        redactor.redact_json_value(&mut details);
        let details_json = serde_json::to_string(&details).map_err(|err| {
            PortError::from(PersistenceError::coded(
                persistence_error_codes::SERIALIZATION_FAILED,
                err.to_string(),
            ))
        })?;
        let (safe_action, _) = redactor.redact_text(&event.action);
        let (safe_status, _) = redactor.redact_text(&event.status);

        let guard = self.lock_conn().map_err(PortError::from)?;
        guard
            .execute(
                "INSERT OR REPLACE INTO audit_events
                 (event_id, document_id, actor, action, status, details_redacted_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    &event.event_id,
                    event.document_id.as_deref(),
                    &event.actor,
                    &safe_action,
                    &safe_status,
                    &details_json,
                    event.created_at_epoch_secs as i64,
                ],
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(())
    }

    fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        let capped = limit.clamp(1, 500) as i64;
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut out = Vec::new();

        if let Some(doc_id) = document_id {
            let mut stmt = guard
                .prepare(
                    "SELECT event_id, document_id, actor, action, status, details_redacted_json, created_at
                     FROM audit_events WHERE document_id = ?1
                     ORDER BY created_at DESC, event_id DESC LIMIT ?2",
                )
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            let rows = stmt
                .query_map(params![doc_id, capped], map_audit_row)
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            for r in rows {
                out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
            }
        } else {
            let mut stmt = guard
                .prepare(
                    "SELECT event_id, document_id, actor, action, status, details_redacted_json, created_at
                     FROM audit_events ORDER BY created_at DESC, event_id DESC LIMIT ?1",
                )
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            let rows = stmt
                .query_map(params![capped], map_audit_row)
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            for r in rows {
                out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
            }
        }
        Ok(out)
    }
}

fn map_audit_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AuditEventRecord> {
    let details_raw: String = row.get(5)?;
    let details_redacted = serde_json::from_str(&details_raw).unwrap_or(serde_json::Value::Null);
    Ok(AuditEventRecord {
        event_id: row.get(0)?,
        document_id: row.get(1)?,
        actor: row.get(2)?,
        action: row.get(3)?,
        status: row.get(4)?,
        details_redacted,
        created_at_epoch_secs: u64::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
    })
}

impl RuntimeRunRepository for SqliteRepository {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
        let redactor = Redactor::new();
        let mut artifact = run.artifact.clone();
        redactor.redact_json_value(&mut artifact);
        let artifact_json = serde_json::to_string(&artifact).map_err(|err| {
            PortError::from(PersistenceError::coded(
                persistence_error_codes::SERIALIZATION_FAILED,
                err.to_string(),
            ))
        })?;
        let guard = self.lock_conn().map_err(PortError::from)?;
        guard
            .execute(
                "INSERT OR REPLACE INTO runtime_runs
                 (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    &run.run_id,
                    &run.document_id,
                    &run.kind,
                    run.document_revision as i64,
                    &run.fingerprint,
                    &run.engine_version,
                    &run.status,
                    &artifact_json,
                    run.created_at_epoch_secs as i64,
                    run.expires_at_epoch_secs.map(|v| v as i64),
                ],
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(())
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let row = guard
            .query_row(
                "SELECT run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at
                 FROM runtime_runs WHERE run_id = ?1",
                params![run_id],
                map_run_row,
            )
            .optional()
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(row)
    }

    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        let capped = limit.clamp(1, 200) as i64;
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut out = Vec::new();
        if let Some(k) = kind {
            let mut stmt = guard
                .prepare(
                    "SELECT run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at
                     FROM runtime_runs WHERE document_id = ?1 AND kind = ?2
                     ORDER BY created_at DESC LIMIT ?3",
                )
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            let rows = stmt
                .query_map(params![document_id, k, capped], map_run_row)
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            for r in rows {
                out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
            }
        } else {
            let mut stmt = guard
                .prepare(
                    "SELECT run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at
                     FROM runtime_runs WHERE document_id = ?1
                     ORDER BY created_at DESC LIMIT ?2",
                )
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            let rows = stmt
                .query_map(params![document_id, capped], map_run_row)
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            for r in rows {
                out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
            }
        }
        Ok(out)
    }

    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let deleted = guard
            .execute(
                "DELETE FROM runtime_runs WHERE expires_at IS NOT NULL AND expires_at <= ?1",
                params![now_epoch_secs as i64],
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(deleted)
    }
}

fn map_run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RuntimeRunRecord> {
    let raw: String = row.get(7)?;
    let artifact = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
    Ok(RuntimeRunRecord {
        run_id: row.get(0)?,
        document_id: row.get(1)?,
        kind: row.get(2)?,
        document_revision: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
        fingerprint: row.get(4)?,
        engine_version: row.get(5)?,
        status: row.get(6)?,
        artifact,
        created_at_epoch_secs: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
        expires_at_epoch_secs: row
            .get::<_, Option<i64>>(9)?
            .and_then(|v| u64::try_from(v).ok()),
    })
}

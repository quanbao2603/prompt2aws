//! `DocumentReadPort`, `DocumentWritePort`, and `HistoryCursorPort` implementations (`ADR-023`).

use p2a_ports::{
    AuditEventRecord, DocumentHistoryCursor, DocumentReadPort, DocumentSummary,
    DocumentVersionRecord, DocumentWritePort, HistoryCursorPort, PortError,
    ProposalTerminalReceipt, RunCasSpec,
};
use p2a_schema::{parse_json, ArchitectureDocument};
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::history_cursor::ensure_history_cursor_row;
use super::{prepare_document, PreparedDocument, SqliteDbHandle};

/// Narrow SQLite repository implementing [`DocumentReadPort`], [`DocumentWritePort`],
/// and [`HistoryCursorPort`].
#[derive(Debug, Clone)]
pub struct SqliteDocumentRepo {
    pub(super) db: SqliteDbHandle,
}

impl SqliteDocumentRepo {
    pub fn new(db: SqliteDbHandle) -> Self {
        Self { db }
    }

    /// Test/legacy seeding helper allowing non-incremental revision setup (outside `DocumentWritePort`).
    #[doc(hidden)]
    pub fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let prepared = prepare_document(doc).map_err(PortError::from)?;
        self.db.with_immediate_tx(|conn| {
            verify_revision_cas(
                conn,
                &prepared.canonical.meta.id,
                expected_revision,
                MissingRevisionPolicy::Conflict,
                "on",
            )?;
            upsert_document_row(conn, &prepared, updated_at_epoch_secs)?;
            ensure_history_cursor_row(conn, &prepared.canonical.meta.id, updated_at_epoch_secs)?;
            Ok(build_document_summary(prepared, updated_at_epoch_secs))
        })
    }
}

impl DocumentReadPort for SqliteDocumentRepo {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        let raw: Option<String> = self.db.with_read_conn(|conn| {
            conn.query_row(
                "SELECT canonical_json FROM documents WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(PersistenceError::from)
        })?;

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

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        self.db.with_read_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, updated_at
                 FROM documents ORDER BY updated_at DESC, id ASC",
            )?;
            let rows = stmt.query_map([], map_document_summary_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok::<_, PersistenceError>(out)
        })
    }
}

impl DocumentWritePort for SqliteDocumentRepo {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        SqliteDocumentRepo::commit_atomic(
            self,
            doc,
            expected_rev,
            version_snapshot,
            audit_event,
            run_cas,
        )
    }

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
        self.db.with_immediate_tx(|conn| {
            verify_revision_cas(
                conn,
                id,
                Some(expected_revision),
                MissingRevisionPolicy::NotFound,
                "deleting",
            )?;
            delete_document_row_cas(conn, id, expected_revision)?;

            // Audit events intentionally retained; runtime_runs cascade via FK ON DELETE CASCADE.
            conn.execute(
                "DELETE FROM runtime_runs WHERE document_id = ?1",
                params![id],
            )?;
            Ok(())
        })
    }

    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        SqliteDocumentRepo::delete_document_with_receipt_atomic(
            self,
            expected_revision,
            id,
            audit_event,
            run_cas,
            receipt,
        )
    }
}

impl HistoryCursorPort for SqliteDocumentRepo {
    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<DocumentHistoryCursor>, PortError> {
        self.db.with_read_conn(|conn| {
            super::history_cursor::read_history_cursor_row(conn, document_id)
        })
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        next_cursor: &DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        SqliteDocumentRepo::apply_history_cursor_transition_atomic(
            self,
            doc,
            expected_rev,
            next_cursor,
            audit_event,
            now_epoch_secs,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MissingRevisionPolicy {
    Conflict,
    NotFound,
}

/// Shared optimistic-concurrency check on `documents.document_revision` used across
/// document writes, deletes, cursor transitions, and version restores.
pub(super) fn verify_revision_cas(
    conn: &Connection,
    doc_id: &str,
    expected_rev: Option<u64>,
    missing_policy: MissingRevisionPolicy,
    operation: &str,
) -> Result<(), PersistenceError> {
    let existing_rev: Option<i64> = conn
        .query_row(
            "SELECT document_revision FROM documents WHERE id = ?1",
            params![doc_id],
            |row| row.get(0),
        )
        .optional()?;

    match (expected_rev, existing_rev) {
        (None, Some(cur)) => Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!("document '{doc_id}' already exists at revision {cur}"),
        )),
        (Some(expected), None) => match missing_policy {
            MissingRevisionPolicy::NotFound => Err(PersistenceError::coded(
                persistence_error_codes::NOT_FOUND,
                format!("document '{doc_id}' not found"),
            )),
            MissingRevisionPolicy::Conflict => Err(PersistenceError::coded(
                persistence_error_codes::CONFLICT,
                format!("document '{doc_id}' does not exist (expected revision {expected})"),
            )),
        },
        (Some(expected), Some(actual)) if actual as u64 != expected => Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!(
                "optimistic concurrency conflict {operation} '{doc_id}': expected revision {expected}, actual {actual}"
            ),
        )),
        _ => Ok(()),
    }
}

pub(super) fn delete_document_row_cas(
    conn: &Connection,
    doc_id: &str,
    expected_revision: u64,
) -> Result<(), PersistenceError> {
    let affected = conn.execute(
        "DELETE FROM documents WHERE id = ?1 AND document_revision = ?2",
        params![doc_id, expected_revision as i64],
    )?;
    if affected == 0 {
        return Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!("document '{doc_id}' revision changed concurrently during delete"),
        ));
    }
    Ok(())
}

pub(super) fn validate_revision_increment(
    doc_id: &str,
    new_rev: u64,
    expected_rev: Option<u64>,
) -> Result<(), PortError> {
    if let Some(exp) = expected_rev {
        if exp.checked_add(1) != Some(new_rev) {
            return Err(PortError::conflict(format!(
                "document '{doc_id}' revision {new_rev} must equal expected_rev + 1 ({})",
                exp.saturating_add(1)
            )));
        }
    }
    Ok(())
}

pub(super) fn resolve_commit_timestamp(
    version_snapshot: Option<&DocumentVersionRecord>,
    audit_event: Option<&AuditEventRecord>,
    run_cas: Option<(&str, &str, &str, u64)>,
) -> u64 {
    version_snapshot
        .map(|v| v.created_at_epoch_secs)
        .or_else(|| audit_event.map(|e| e.created_at_epoch_secs))
        .or_else(|| run_cas.map(|(_, _, _, ts)| ts))
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        })
}

pub(super) fn upsert_document_row(
    conn: &Connection,
    prepared: &PreparedDocument,
    updated_at_epoch_secs: u64,
) -> Result<(), PersistenceError> {
    conn.execute(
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
            &prepared.canonical.meta.id,
            &prepared.canonical.meta.title,
            i64::from(prepared.canonical.schema_version),
            &prepared.canonical.spec_revision,
            prepared.canonical.document_revision as i64,
            &prepared.topo_fp,
            &prepared.full_fp,
            &prepared.json,
            updated_at_epoch_secs as i64,
        ],
    )?;
    Ok(())
}

pub(super) fn build_document_summary(
    prepared: PreparedDocument,
    updated_at_epoch_secs: u64,
) -> DocumentSummary {
    DocumentSummary {
        id: prepared.canonical.meta.id,
        title: prepared.canonical.meta.title,
        schema_version: prepared.canonical.schema_version,
        spec_revision: prepared.canonical.spec_revision,
        document_revision: prepared.canonical.document_revision,
        topology_fingerprint: prepared.topo_fp,
        full_fingerprint: prepared.full_fp,
        updated_at_epoch_secs,
    }
}

fn map_document_summary_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DocumentSummary> {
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
}

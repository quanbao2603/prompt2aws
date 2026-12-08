//! `DocumentRepository` trait implementation, CRUD queries, and shared CAS/row helpers.

use p2a_ports::{
    AuditEventRecord, DocumentHistoryCursor, DocumentRepository, DocumentSummary,
    DocumentVersionRecord, PortError, ProposalTerminalReceipt, RunCasSpec,
};
use p2a_schema::{parse_json, ArchitectureDocument};
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::history_cursor::ensure_history_cursor_row;
use super::{prepare_document, PreparedDocument, SqliteRepository};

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
        let prepared = prepare_document(doc).map_err(PortError::from)?;
        self.with_immediate_tx(|conn| {
            check_document_revision_cas(conn, &prepared.canonical.meta.id, expected_revision)?;
            upsert_document_row(conn, &prepared, updated_at_epoch_secs)?;
            ensure_history_cursor_row(conn, &prepared.canonical.meta.id, updated_at_epoch_secs)?;
            Ok(build_document_summary(prepared, updated_at_epoch_secs))
        })
    }

    fn commit_document_change_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<DocumentSummary, PortError> {
        SqliteRepository::commit_document_change_atomic(
            self,
            doc,
            expected_rev,
            version_snapshot,
            audit_event,
            run_cas,
        )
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
            .query_map([], map_document_summary_row)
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
        self.with_immediate_tx(|conn| {
            let existing_rev: Option<i64> = conn
                .query_row(
                    "SELECT document_revision FROM documents WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()?;

            match existing_rev {
                None => {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::NOT_FOUND,
                        format!("document '{id}' not found"),
                    ));
                }
                Some(actual) if actual as u64 != expected_revision => {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::CONFLICT,
                        format!(
                            "optimistic concurrency conflict deleting '{id}': expected revision {expected_revision}, actual {actual}"
                        ),
                    ));
                }
                Some(_) => {}
            }

            let affected = conn.execute(
                "DELETE FROM documents WHERE id = ?1 AND document_revision = ?2",
                params![id, expected_revision as i64],
            )?;
            if affected == 0 {
                return Err(PersistenceError::coded(
                    persistence_error_codes::CONFLICT,
                    format!("document '{id}' revision changed concurrently during delete"),
                ));
            }

            // Audit events intentionally retained; runtime_runs cascade via FK ON DELETE CASCADE.
            conn.execute(
                "DELETE FROM runtime_runs WHERE document_id = ?1",
                params![id],
            )?;
            Ok(())
        })
    }

    fn commit_document_change_with_cas_v6(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        SqliteRepository::commit_document_change_with_cas_v6(
            self,
            doc,
            expected_rev,
            version_snapshot,
            audit_event,
            run_cas,
        )
    }

    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        SqliteRepository::delete_document_with_receipt_atomic(
            self,
            expected_revision,
            id,
            audit_event,
            run_cas,
            receipt,
        )
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        next_cursor: &DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        SqliteRepository::apply_history_cursor_transition_atomic(
            self,
            doc,
            expected_rev,
            next_cursor,
            audit_event,
            now_epoch_secs,
        )
    }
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

pub(super) fn check_document_revision_cas(
    conn: &Connection,
    doc_id: &str,
    expected_rev: Option<u64>,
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
        (Some(expected), None) => Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!("document '{doc_id}' does not exist (expected revision {expected})"),
        )),
        (Some(expected), Some(actual)) if actual as u64 != expected => Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!(
                "optimistic concurrency conflict on '{doc_id}': expected revision {expected}, actual {actual}"
            ),
        )),
        _ => Ok(()),
    }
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

//! `DocumentRepository` implementation and atomic multi-table document commit transaction.

use p2a_ports::{
    AuditEventRecord, DocumentRepository, DocumentSummary, DocumentVersionRecord, PortError,
    ProposalTerminalReceipt, RunCasSpec,
};
use p2a_schema::{parse_json, ArchitectureDocument};
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::audit::{insert_audit_row, prepare_redacted_audit_row};
use super::runs::{apply_run_delete_cas_v6, apply_run_status_cas_v6, insert_terminal_receipt_row};
use super::versions::insert_version_record_row;
use super::{prepare_document, PreparedDocument, SqliteRepository};

impl SqliteRepository {
    /// Atomically commits a document mutation together with an optional immutable version snapshot,
    /// optional redacted audit event, and optional `runtime_runs` status CAS transition inside ONE
    /// `BEGIN IMMEDIATE ... COMMIT` SQLite transaction (`P1-5`, `AGENTS.md` §16.0).
    ///
    /// Invariants enforced atomically (any failure rolls back ALL writes cleanly):
    /// - When `expected_rev` is `None`, the document must not yet exist.
    /// - When `expected_rev` is `Some(exp)`, the stored `document_revision` must equal `exp` AND
    ///   `doc.document_revision` must equal `exp + 1` (checked arithmetic; otherwise `PortErrorCategory::Conflict`).
    /// - `version_snapshot` uses strict `INSERT INTO document_versions` (never overwrites prior history).
    /// - `audit_event` is redacted via [`p2a_security::Redactor`] and uses strict `INSERT INTO audit_events` (duplicate `event_id` fails with `Conflict`).
    /// - `run_cas`, when provided as `(run_id, expected_status, new_status, updated_at_epoch_secs)`,
    ///   executes `UPDATE runtime_runs SET status = ?1, updated_at_epoch_secs = ?2 WHERE run_id = ?3 AND status = ?4`
    ///   and verifies exactly 1 row was updated (returning `PortErrorCategory::Conflict` on race -> full rollback).
    pub fn commit_document_change_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<DocumentSummary, PortError> {
        let prepared = prepare_document(doc).map_err(PortError::from)?;
        validate_revision_increment(
            &prepared.canonical.meta.id,
            prepared.canonical.document_revision,
            expected_rev,
        )?;
        let updated_at = resolve_commit_timestamp(version_snapshot, audit_event, run_cas);
        let prepared_audit = match audit_event {
            Some(ev) => Some(prepare_redacted_audit_row(ev).map_err(PortError::from)?),
            None => None,
        };

        self.with_immediate_tx(|conn| {
            check_document_revision_cas(conn, &prepared.canonical.meta.id, expected_rev)?;
            upsert_document_row(conn, &prepared, updated_at)?;
            if let Some(ver) = version_snapshot {
                insert_version_record_row(conn, &prepared, ver)?;
            }
            if let Some(ref ev) = prepared_audit {
                insert_audit_row(conn, ev)?;
            }
            if let Some((run_id, expected_status, new_status, run_updated_at)) = run_cas {
                let changed = conn.execute(
                    "UPDATE runtime_runs
                     SET status = ?1,
                         state_revision = state_revision + 1,
                         document_id = ?2,
                         updated_at_epoch_secs = ?3
                     WHERE run_id = ?4 AND target_document_id = ?2 AND status = ?5",
                    params![
                        new_status,
                        &prepared.canonical.meta.id,
                        run_updated_at as i64,
                        run_id,
                        expected_status,
                    ],
                )?;
                if changed != 1 {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::CONFLICT,
                        format!(
                            "runtime_runs CAS conflict on run '{run_id}': expected status '{expected_status}' (updated {changed} row(s))"
                        ),
                    ));
                }
            }
            Ok(build_document_summary(prepared, updated_at))
        })
    }

    pub fn commit_document_change_with_cas_v6(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        let prepared = prepare_document(doc).map_err(PortError::from)?;
        validate_revision_increment(
            &prepared.canonical.meta.id,
            prepared.canonical.document_revision,
            expected_rev,
        )?;
        let legacy_tuple = run_cas
            .as_ref()
            .map(|c| (c.run_id, c.expected_status, c.new_status, c.now_epoch_secs));
        let updated_at = resolve_commit_timestamp(version_snapshot, audit_event, legacy_tuple);
        let prepared_audit = match audit_event {
            Some(ev) => Some(prepare_redacted_audit_row(ev).map_err(PortError::from)?),
            None => None,
        };

        self.with_immediate_tx(|conn| {
            check_document_revision_cas(conn, &prepared.canonical.meta.id, expected_rev)?;
            upsert_document_row(conn, &prepared, updated_at)?;
            if let Some(ver) = version_snapshot {
                insert_version_record_row(conn, &prepared, ver)?;
            }
            if let Some(ref ev) = prepared_audit {
                insert_audit_row(conn, ev)?;
            }
            if let Some(ref spec) = run_cas {
                apply_run_status_cas_v6(
                    conn,
                    spec.run_id,
                    &prepared.canonical.meta.id,
                    spec.expected_status,
                    spec.expected_state_revision,
                    spec.new_status,
                    spec.now_epoch_secs,
                )?;
                if let Some(receipt) = spec.terminal_receipt {
                    insert_terminal_receipt_row(conn, receipt)?;
                }
            }
            Ok(build_document_summary(prepared, updated_at))
        })
    }

    pub fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        let prepared_audit = prepare_redacted_audit_row(audit_event).map_err(PortError::from)?;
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

            if let Some(ref spec) = run_cas {
                apply_run_delete_cas_v6(
                    conn,
                    spec.run_id,
                    id,
                    spec.expected_status,
                    spec.expected_state_revision,
                    spec.new_status,
                    spec.now_epoch_secs,
                )?;
            }
            insert_terminal_receipt_row(conn, receipt)?;
            insert_audit_row(conn, &prepared_audit)?;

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
            Ok(())
        })
    }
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
        let prepared = prepare_document(doc).map_err(PortError::from)?;
        self.with_immediate_tx(|conn| {
            check_document_revision_cas(conn, &prepared.canonical.meta.id, expected_revision)?;
            upsert_document_row(conn, &prepared, updated_at_epoch_secs)?;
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
}

fn validate_revision_increment(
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

fn resolve_commit_timestamp(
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

fn check_document_revision_cas(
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

fn upsert_document_row(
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

fn build_document_summary(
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

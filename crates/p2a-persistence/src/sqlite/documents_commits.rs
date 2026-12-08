//! Atomic multi-table document commit & receipt-preserving delete transactions (`P1-5`, `ADR-013`).

use p2a_ports::{
    AuditEventRecord, DocumentHistoryCursor, DocumentSummary, DocumentVersionRecord, PortError,
    ProposalTerminalReceipt, RunCasSpec,
};
use p2a_schema::ArchitectureDocument;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::audit::{insert_audit_row, prepare_redacted_audit_row};
use super::documents::{
    build_document_summary, check_document_revision_cas, resolve_commit_timestamp,
    upsert_document_row, validate_revision_increment,
};
use super::history_cursor::{ensure_history_cursor_row, upsert_history_cursor_row};
use super::runs::{apply_run_delete_cas_v6, apply_run_status_cas_v6, insert_terminal_receipt_row};
use super::versions::insert_version_record_row;
use super::{prepare_document, PreparedDocument, SqliteRepository};

enum CommitRunCas<'a> {
    Legacy(&'a str, &'a str, &'a str, u64),
    V6(&'a RunCasSpec<'a>),
}

impl SqliteRepository {
    /// Atomically commits a document mutation together with an optional immutable version snapshot,
    /// optional redacted audit event, and optional `runtime_runs` status CAS transition inside ONE
    /// `BEGIN IMMEDIATE ... COMMIT` SQLite transaction (`P1-5`, `AGENTS.md` §16.0).
    pub fn commit_document_change_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<DocumentSummary, PortError> {
        let updated_at = resolve_commit_timestamp(version_snapshot, audit_event, run_cas);
        let cas = run_cas.map(|(r, exp, new_st, ts)| CommitRunCas::Legacy(r, exp, new_st, ts));
        self.commit_document_tx_inner(
            doc,
            expected_rev,
            version_snapshot,
            audit_event,
            updated_at,
            cas,
        )
    }

    pub fn commit_document_change_with_cas_v6(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        let legacy_tuple = run_cas
            .as_ref()
            .map(|c| (c.run_id, c.expected_status, c.new_status, c.now_epoch_secs));
        let updated_at = resolve_commit_timestamp(version_snapshot, audit_event, legacy_tuple);
        let cas = run_cas.as_ref().map(CommitRunCas::V6);
        self.commit_document_tx_inner(
            doc,
            expected_rev,
            version_snapshot,
            audit_event,
            updated_at,
            cas,
        )
    }

    fn commit_document_tx_inner(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        updated_at: u64,
        run_cas: Option<CommitRunCas<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        let prepared = prepare_document(doc).map_err(PortError::from)?;
        validate_revision_increment(
            &prepared.canonical.meta.id,
            prepared.canonical.document_revision,
            expected_rev,
        )?;
        let prepared_audit = match audit_event {
            Some(ev) => Some(prepare_redacted_audit_row(ev).map_err(PortError::from)?),
            None => None,
        };

        self.with_immediate_tx(|conn| {
            check_document_revision_cas(conn, &prepared.canonical.meta.id, expected_rev)?;
            upsert_document_row(conn, &prepared, updated_at)?;
            update_cursor_for_commit(conn, &prepared, version_snapshot, updated_at)?;
            if let Some(ref ev) = prepared_audit {
                insert_audit_row(conn, ev)?;
            }
            if let Some(cas) = run_cas {
                apply_commit_run_cas(conn, &prepared.canonical.meta.id, cas)?;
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

fn update_cursor_for_commit(
    conn: &Connection,
    prepared: &PreparedDocument,
    version_snapshot: Option<&DocumentVersionRecord>,
    updated_at: u64,
) -> Result<(), PersistenceError> {
    if let Some(ver) = version_snapshot {
        let new_ver_id = insert_version_record_row(conn, prepared, ver)?;
        let cursor = DocumentHistoryCursor {
            document_id: prepared.canonical.meta.id.clone(),
            current_version_id: Some(new_ver_id),
            redo_stack: Vec::new(),
        };
        upsert_history_cursor_row(conn, &cursor, updated_at)?;
    } else {
        ensure_history_cursor_row(conn, &prepared.canonical.meta.id, updated_at)?;
    }
    Ok(())
}

fn apply_commit_run_cas(
    conn: &Connection,
    document_id: &str,
    cas: CommitRunCas<'_>,
) -> Result<(), PersistenceError> {
    match cas {
        CommitRunCas::Legacy(run_id, expected_status, new_status, run_updated_at) => {
            let changed = conn.execute(
                "UPDATE runtime_runs
                 SET status = ?1,
                     state_revision = state_revision + 1,
                     document_id = ?2,
                     updated_at_epoch_secs = ?3
                 WHERE run_id = ?4 AND target_document_id = ?2 AND status = ?5",
                params![
                    new_status,
                    document_id,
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
            Ok(())
        }
        CommitRunCas::V6(spec) => {
            apply_run_status_cas_v6(
                conn,
                spec.run_id,
                document_id,
                spec.expected_status,
                spec.expected_state_revision,
                spec.new_status,
                spec.now_epoch_secs,
            )?;
            if let Some(receipt) = spec.terminal_receipt {
                insert_terminal_receipt_row(conn, receipt)?;
            }
            Ok(())
        }
    }
}

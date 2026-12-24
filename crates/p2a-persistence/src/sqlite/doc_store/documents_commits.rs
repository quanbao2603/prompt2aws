//! Atomic multi-table document commit, delete, and receipt-preserving delete transactions (`P1-5`, `ADR-013`).

use p2a_ports::{
    AuditEventRecord, DocumentHistoryCursor, DocumentSummary, DocumentVersionRecord, PortError,
    ProposalTerminalReceipt, RunCasSpec,
};
use p2a_schema::ArchitectureDocument;
use rusqlite::{params, Connection};

use crate::error::PersistenceError;

use super::super::audit::{insert_audit_row, prepare_redacted_audit_row};
use super::super::runs::{
    apply_run_delete_cas_v6, apply_run_status_cas_v6, insert_terminal_receipt_row,
};
use super::super::{prepare_document, PreparedDocument, SqliteDbHandle};
use super::doc_rows::{
    build_document_summary, delete_document_row_cas, ensure_history_cursor_row,
    insert_version_record_row, resolve_commit_timestamp, upsert_document_row,
    upsert_history_cursor_row, validate_revision_increment, verify_revision_cas,
    MissingRevisionPolicy,
};

/// Atomically commits a document mutation together with an optional immutable version snapshot,
/// optional redacted audit event, and optional DB v6 `RunCasSpec` transition inside ONE
/// `BEGIN IMMEDIATE ... COMMIT` SQLite transaction (`P1-5`, `ADR-013`, `ADR-023`).
pub(super) fn commit_atomic_impl(
    db: &SqliteDbHandle,
    doc: &ArchitectureDocument,
    expected_rev: Option<u64>,
    version_snapshot: Option<&DocumentVersionRecord>,
    audit_event: Option<&AuditEventRecord>,
    run_cas: Option<RunCasSpec<'_>>,
) -> Result<DocumentSummary, PortError> {
    let cas_ts = run_cas
        .as_ref()
        .map(|c| (c.run_id, c.expected_status, c.new_status, c.now_epoch_secs));
    let updated_at = resolve_commit_timestamp(version_snapshot, audit_event, cas_ts);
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

    db.with_immediate_tx(|conn| {
        verify_revision_cas(
            conn,
            &prepared.canonical.meta.id,
            expected_rev,
            MissingRevisionPolicy::Conflict,
            "on",
        )?;
        upsert_document_row(conn, &prepared, updated_at)?;
        update_cursor_for_commit(conn, &prepared, version_snapshot, updated_at)?;
        if let Some(ref ev) = prepared_audit {
            insert_audit_row(conn, ev)?;
        }
        if let Some(ref spec) = run_cas {
            apply_commit_run_cas(conn, &prepared.canonical.meta.id, spec)?;
        }
        Ok(build_document_summary(prepared, updated_at))
    })
}

pub(super) fn delete_document_with_receipt_atomic_impl(
    db: &SqliteDbHandle,
    expected_revision: u64,
    id: &str,
    audit_event: &AuditEventRecord,
    run_cas: Option<RunCasSpec<'_>>,
    receipt: &ProposalTerminalReceipt,
) -> Result<(), PortError> {
    let prepared_audit = prepare_redacted_audit_row(audit_event).map_err(PortError::from)?;
    db.with_immediate_tx(|conn| {
        verify_revision_cas(
            conn,
            id,
            Some(expected_revision),
            MissingRevisionPolicy::NotFound,
            "deleting",
        )?;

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
        delete_document_row_cas(conn, id, expected_revision)?;
        Ok(())
    })
}

pub(super) fn delete_document_impl(
    db: &SqliteDbHandle,
    expected_revision: u64,
    id: &str,
) -> Result<(), PortError> {
    db.with_immediate_tx(|conn| {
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
    spec: &RunCasSpec<'_>,
) -> Result<(), PersistenceError> {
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

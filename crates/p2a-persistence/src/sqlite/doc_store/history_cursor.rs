//! Atomic history-cursor transition (`F-R17-06`, DB v7).

use p2a_ports::{AuditEventRecord, DocumentHistoryCursor, DocumentSummary, PortError};
use p2a_schema::ArchitectureDocument;

use super::super::audit::{insert_audit_row, prepare_redacted_audit_row};
use super::super::{prepare_document, SqliteDbHandle};
use super::doc_rows::{
    build_document_summary, upsert_document_row, upsert_history_cursor_row,
    validate_revision_increment, verify_revision_cas, MissingRevisionPolicy,
};

pub(super) fn apply_history_cursor_transition_atomic_impl(
    db: &SqliteDbHandle,
    doc: &ArchitectureDocument,
    expected_rev: u64,
    next_cursor: &DocumentHistoryCursor,
    audit_event: &AuditEventRecord,
    now_epoch_secs: u64,
) -> Result<DocumentSummary, PortError> {
    let prepared = prepare_document(doc).map_err(PortError::from)?;
    if next_cursor.document_id != prepared.canonical.meta.id {
        return Err(PortError::invalid_input(format!(
            "history cursor document_id '{}' does not match '{}'",
            next_cursor.document_id, prepared.canonical.meta.id
        )));
    }
    validate_revision_increment(
        &prepared.canonical.meta.id,
        prepared.canonical.document_revision,
        Some(expected_rev),
    )?;
    let prepared_audit = prepare_redacted_audit_row(audit_event).map_err(PortError::from)?;
    db.with_immediate_tx(|conn| {
        verify_revision_cas(
            conn,
            &prepared.canonical.meta.id,
            Some(expected_rev),
            MissingRevisionPolicy::Conflict,
            "on",
        )?;
        upsert_document_row(conn, &prepared, now_epoch_secs)?;
        upsert_history_cursor_row(conn, next_cursor, now_epoch_secs)?;
        insert_audit_row(conn, &prepared_audit)?;
        Ok(build_document_summary(prepared, now_epoch_secs))
    })
}

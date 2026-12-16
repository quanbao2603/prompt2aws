//! SQLite helpers and atomic transitions for `document_history_cursor` (`F-R17-06`, DB v7).

use p2a_ports::{
    AuditEventRecord, DocumentHistoryCursor, DocumentSummary, PortError, MAX_REDO_STACK,
};
use p2a_schema::ArchitectureDocument;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::audit::{insert_audit_row, prepare_redacted_audit_row};
use super::documents::{
    build_document_summary, upsert_document_row, validate_revision_increment, verify_revision_cas,
    MissingRevisionPolicy, SqliteDocumentRepo,
};
use super::prepare_document;

impl SqliteDocumentRepo {
    pub fn apply_history_cursor_transition_atomic(
        &self,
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
        self.db.with_immediate_tx(|conn| {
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
}

pub(super) fn ensure_history_cursor_row(
    conn: &Connection,
    document_id: &str,
    updated_at: u64,
) -> Result<(), PersistenceError> {
    conn.execute(
        "INSERT OR IGNORE INTO document_history_cursor
         (document_id, current_version_id, redo_stack_json, updated_at)
         VALUES (?1, NULL, '[]', ?2)",
        params![document_id, updated_at as i64],
    )?;
    Ok(())
}

pub(super) fn upsert_history_cursor_row(
    conn: &Connection,
    cursor: &DocumentHistoryCursor,
    updated_at: u64,
) -> Result<(), PersistenceError> {
    let mut clamped = cursor.clone();
    clamped.clamp_redo_stack();
    let redo_json = serde_json::to_string(&clamped.redo_stack).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::SERIALIZATION_FAILED,
            format!("failed serializing redo_stack_json: {err}"),
        )
    })?;
    conn.execute(
        "INSERT INTO document_history_cursor
         (document_id, current_version_id, redo_stack_json, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(document_id) DO UPDATE SET
           current_version_id = excluded.current_version_id,
           redo_stack_json = excluded.redo_stack_json,
           updated_at = excluded.updated_at",
        params![
            &clamped.document_id,
            clamped.current_version_id.as_deref(),
            &redo_json,
            updated_at as i64,
        ],
    )?;
    Ok(())
}

pub(super) fn read_history_cursor_row(
    conn: &Connection,
    document_id: &str,
) -> Result<Option<DocumentHistoryCursor>, PersistenceError> {
    let row: Option<(String, Option<String>, String)> = conn
        .query_row(
            "SELECT document_id, current_version_id, redo_stack_json
             FROM document_history_cursor WHERE document_id = ?1",
            params![document_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    match row {
        Some((doc_id, current_version_id, redo_json)) => {
            let mut redo_stack: Vec<String> = serde_json::from_str(&redo_json).map_err(|err| {
                PersistenceError::coded(
                    persistence_error_codes::SERIALIZATION_FAILED,
                    format!("failed parsing redo_stack_json for '{doc_id}': {err}"),
                )
            })?;
            if redo_stack.len() > MAX_REDO_STACK {
                redo_stack.truncate(MAX_REDO_STACK);
            }
            Ok(Some(DocumentHistoryCursor {
                document_id: doc_id,
                current_version_id,
                redo_stack,
            }))
        }
        None => Ok(None),
    }
}

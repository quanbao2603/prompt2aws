//! `DocumentReadPort`, `DocumentWritePort`, and `HistoryCursorPort` implementations (`ADR-023`).

use p2a_ports::{
    AuditEventRecord, DocumentHistoryCursor, DocumentReadPort, DocumentSummary,
    DocumentVersionRecord, DocumentWritePort, HistoryCursorPort, PortError,
    ProposalTerminalReceipt, RunCasSpec,
};
use p2a_schema::{parse_json, ArchitectureDocument};
use rusqlite::{params, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::super::{prepare_document, SqliteDbHandle};
use super::doc_rows::{
    build_document_summary, ensure_history_cursor_row, map_document_summary_row,
    read_history_cursor_row, upsert_document_row, verify_revision_cas, MissingRevisionPolicy,
};
use super::documents_commits::{
    commit_atomic_impl, delete_document_impl, delete_document_with_receipt_atomic_impl,
};
use super::history_cursor::apply_history_cursor_transition_atomic_impl;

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
        commit_atomic_impl(
            &self.db,
            doc,
            expected_rev,
            version_snapshot,
            audit_event,
            run_cas,
        )
    }

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
        delete_document_impl(&self.db, expected_revision, id)
    }

    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        delete_document_with_receipt_atomic_impl(
            &self.db,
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
        self.db
            .with_read_conn(|conn| read_history_cursor_row(conn, document_id))
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        next_cursor: &DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        apply_history_cursor_transition_atomic_impl(
            &self.db,
            doc,
            expected_rev,
            next_cursor,
            audit_event,
            now_epoch_secs,
        )
    }
}

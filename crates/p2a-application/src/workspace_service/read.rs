//! Read-only document, audit, and version cursor lookups (`S2-3`).

use p2a_ports::{AuditEventRecord, DocumentSummary};
use p2a_schema::ArchitectureDocument;

use super::{DocumentLifecycleService, VersionHistoryService};
use crate::ApplicationError;

impl<'a> DocumentLifecycleService<'a> {
    pub fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        self.doc_reads
            .list_documents()
            .map_err(ApplicationError::Port)
    }

    pub fn open_document(
        &self,
        id: &str,
    ) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        self.doc_reads
            .get_document(id)
            .map_err(ApplicationError::Port)
    }

    /// Lists redacted audit events (optionally filtered by `document_id`).
    pub fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        self.audit
            .list_events(document_id, limit)
            .map_err(ApplicationError::Port)
    }

    pub(crate) fn latest_version_id(&self, document_id: &str) -> Option<String> {
        if let Ok(Some(cursor)) = self.history_cursor.get_history_cursor(document_id) {
            return cursor.current_version_id;
        }
        self.versions
            .list_versions(document_id)
            .ok()
            .and_then(|v| v.first().map(|x| x.version_id.clone()))
    }
}

impl<'a> VersionHistoryService<'a> {
    /// Lists redacted audit events (optionally filtered by `document_id`).
    pub fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        self.lifecycle.list_audit_events(document_id, limit)
    }
}

use p2a_ports::{
    ArchitectureDocument, AuditEventRecord, AuditLogPort, ChatHistoryRepository, ChatMessageRecord,
    DocumentHistoryCursor, DocumentRepository, DocumentSummary, DocumentVersionRecord,
    DocumentVersionSnapshot, DocumentVersionSummary, ModelProfileMetadataRecord,
    ModelProfileMetadataRepository, PortError, RunCasSpec, VersionRepository,
};

use super::ReadExistingFallbackRepo;

impl DocumentRepository for ReadExistingFallbackRepo {
    fn get_document(&self, _id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn save_document(
        &self,
        _expected_revision: Option<u64>,
        _doc: &ArchitectureDocument,
        _updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        Err(self.write_err())
    }

    fn commit_document_change_atomic(
        &self,
        _doc: &ArchitectureDocument,
        _expected_rev: Option<u64>,
        _version_snapshot: Option<&DocumentVersionRecord>,
        _audit_event: Option<&AuditEventRecord>,
        _run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<DocumentSummary, PortError> {
        Err(self.write_err())
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn delete_document(&self, _expected_revision: u64, _id: &str) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn commit_document_change_with_cas_v6(
        &self,
        _doc: &ArchitectureDocument,
        _expected_rev: Option<u64>,
        _version_snapshot: Option<&DocumentVersionRecord>,
        _audit_event: Option<&AuditEventRecord>,
        _run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        Err(self.write_err())
    }

    fn delete_document_with_receipt_atomic(
        &self,
        _expected_revision: u64,
        _id: &str,
        _audit_event: &AuditEventRecord,
        _run_cas: Option<RunCasSpec<'_>>,
        _receipt: &p2a_ports::ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        _doc: &ArchitectureDocument,
        _expected_rev: u64,
        _next_cursor: &DocumentHistoryCursor,
        _audit_event: &AuditEventRecord,
        _now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        Err(self.write_err())
    }
}

impl VersionRepository for ReadExistingFallbackRepo {
    fn create_version(
        &self,
        _doc: &ArchitectureDocument,
        _parent_version_id: Option<&str>,
        _actor: &str,
        _summary: &str,
        _created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        Err(self.write_err())
    }

    fn list_versions(&self, _document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn get_version_snapshot(
        &self,
        _document_id: &str,
        _version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn get_history_cursor(
        &self,
        _document_id: &str,
    ) -> Result<Option<DocumentHistoryCursor>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn restore_version(
        &self,
        _expected_revision: u64,
        _document_id: &str,
        _version_id: &str,
        _actor: &str,
        _now_epoch_secs: u64,
    ) -> Result<(ArchitectureDocument, DocumentVersionSummary), PortError> {
        Err(self.write_err())
    }
}

impl AuditLogPort for ReadExistingFallbackRepo {
    fn record_event(&self, _event: &AuditEventRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn list_events(
        &self,
        _document_id: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }
}

impl ChatHistoryRepository for ReadExistingFallbackRepo {
    fn append_message(&self, _msg: &ChatMessageRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn list_messages(
        &self,
        _document_id: &str,
        _limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn clear_messages(&self, _document_id: &str) -> Result<usize, PortError> {
        Err(self.write_err())
    }
}

impl ModelProfileMetadataRepository for ReadExistingFallbackRepo {
    fn list_metadata(&self) -> Result<Vec<ModelProfileMetadataRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn get_metadata(&self, _id: &str) -> Result<Option<ModelProfileMetadataRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn upsert_metadata(&self, _record: &ModelProfileMetadataRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn delete_metadata(&self, _id: &str) -> Result<bool, PortError> {
        Err(self.write_err())
    }
}

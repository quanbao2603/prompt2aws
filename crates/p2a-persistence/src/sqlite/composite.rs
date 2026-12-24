//! Trait delegations from composite [`SqliteRepository`] to the 8 cohesive per-port
//! repositories so existing callers and port conformance suites remain compatible (`ADR-023`).

use p2a_ports::{
    AuditEventRecord, AuditLogPort, ChatHistoryRepository, ChatMessageRecord,
    DocumentHistoryCursor, DocumentReadPort, DocumentSummary, DocumentVersionRecord,
    DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort, DriftIntentRepository,
    DriftSyncIntentRecord, HistoryCursorPort, ModelProfileMetadataRecord,
    ModelProfileMetadataRepository, PortError, ProposalLifecyclePort, ProposalQueryFilter,
    ProposalQueryPort, ProposalRecord, ProposalSyncSummary, ProposalTerminalReceipt, RunCasSpec,
    RunStateCasUpdate, RuntimeRunRecord, RuntimeRunStore, RuntimeRunSyncSummary,
    VersionSnapshotPort, WorkspaceWatermarkPort,
};
use p2a_schema::ArchitectureDocument;

use super::SqliteRepository;

impl SqliteRepository {
    #[doc(hidden)]
    pub fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        self.documents()
            .save_document(expected_revision, doc, updated_at_epoch_secs)
    }

    pub fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        self.documents()
            .commit_atomic(doc, expected_rev, version_snapshot, audit_event, run_cas)
    }

    pub fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        self.documents().delete_document_with_receipt_atomic(
            expected_revision,
            id,
            audit_event,
            run_cas,
            receipt,
        )
    }

    pub fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        next_cursor: &DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        self.documents().apply_history_cursor_transition_atomic(
            doc,
            expected_rev,
            next_cursor,
            audit_event,
            now_epoch_secs,
        )
    }

    #[doc(hidden)]
    pub fn restore_version(
        &self,
        expected_revision: u64,
        document_id: &str,
        version_id: &str,
        actor: &str,
        now_epoch_secs: u64,
    ) -> Result<(ArchitectureDocument, DocumentVersionSummary), PortError> {
        self.versions().restore_version(
            expected_revision,
            document_id,
            version_id,
            actor,
            now_epoch_secs,
        )
    }
}

impl DocumentReadPort for SqliteRepository {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        self.documents().get_document(id)
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        self.documents().list_documents()
    }
}

impl DocumentWritePort for SqliteRepository {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        self.documents()
            .commit_atomic(doc, expected_rev, version_snapshot, audit_event, run_cas)
    }

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
        self.documents().delete_document(expected_revision, id)
    }

    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        self.documents().delete_document_with_receipt_atomic(
            expected_revision,
            id,
            audit_event,
            run_cas,
            receipt,
        )
    }
}

impl HistoryCursorPort for SqliteRepository {
    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<DocumentHistoryCursor>, PortError> {
        self.documents().get_history_cursor(document_id)
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        next_cursor: &DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        self.documents().apply_history_cursor_transition_atomic(
            doc,
            expected_rev,
            next_cursor,
            audit_event,
            now_epoch_secs,
        )
    }
}

impl VersionSnapshotPort for SqliteRepository {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        self.versions().create_version(
            doc,
            parent_version_id,
            actor,
            summary,
            created_at_epoch_secs,
        )
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        self.versions().list_versions(document_id)
    }

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        self.versions()
            .get_version_snapshot(document_id, version_id)
    }
}

impl AuditLogPort for SqliteRepository {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        self.audit().record_event(event)
    }

    fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        self.audit().list_events(document_id, limit)
    }
}

impl ChatHistoryRepository for SqliteRepository {
    fn append_message(&self, msg: &ChatMessageRecord) -> Result<(), PortError> {
        self.chat().append_message(msg)
    }

    fn list_messages(
        &self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, PortError> {
        self.chat().list_messages(document_id, limit)
    }

    fn clear_messages(&self, document_id: &str) -> Result<usize, PortError> {
        self.chat().clear_messages(document_id)
    }
}

impl ModelProfileMetadataRepository for SqliteRepository {
    fn list_metadata(&self) -> Result<Vec<ModelProfileMetadataRecord>, PortError> {
        self.model_profiles().list_metadata()
    }

    fn get_metadata(&self, id: &str) -> Result<Option<ModelProfileMetadataRecord>, PortError> {
        self.model_profiles().get_metadata(id)
    }

    fn upsert_metadata(&self, record: &ModelProfileMetadataRecord) -> Result<(), PortError> {
        self.model_profiles().upsert_metadata(record)
    }

    fn delete_metadata(&self, id: &str) -> Result<bool, PortError> {
        self.model_profiles().delete_metadata(id)
    }
}

impl DriftIntentRepository for SqliteRepository {
    fn save_drift_intent(&self, intent: &DriftSyncIntentRecord) -> Result<(), PortError> {
        self.drift_intents().save_drift_intent(intent)
    }

    fn update_drift_intent_state(
        &self,
        intent_id: &str,
        expected_state: &str,
        new_state: &str,
        updated_at_epoch_secs: u64,
    ) -> Result<(), PortError> {
        self.drift_intents().update_drift_intent_state(
            intent_id,
            expected_state,
            new_state,
            updated_at_epoch_secs,
        )
    }

    fn list_pending_drift_intents(
        &self,
        limit: usize,
    ) -> Result<Vec<DriftSyncIntentRecord>, PortError> {
        self.drift_intents().list_pending_drift_intents(limit)
    }

    fn get_drift_intent(
        &self,
        intent_id: &str,
    ) -> Result<Option<DriftSyncIntentRecord>, PortError> {
        self.drift_intents().get_drift_intent(intent_id)
    }

    fn complete_drift_intent_with_run_cas(
        &self,
        intent_id: &str,
        expected_intent_state: &str,
        run_cas: RunCasSpec<'_>,
        audit_event: &AuditEventRecord,
    ) -> Result<(), PortError> {
        self.drift_intents().complete_drift_intent_with_run_cas(
            intent_id,
            expected_intent_state,
            run_cas,
            audit_event,
        )
    }
}

impl RuntimeRunStore for SqliteRepository {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
        self.proposals().save_run(run)
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        self.proposals().get_run(run_id)
    }

    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        self.proposals().list_runs(document_id, kind, limit)
    }

    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
        self.proposals().purge_expired_runs(now_epoch_secs)
    }

    fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        self.proposals().list_run_sync_summaries(kind, limit)
    }
}

impl ProposalLifecyclePort for SqliteRepository {
    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        self.proposals().save_proposal(record)
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        self.proposals().get_proposal(run_id)
    }

    fn transition_run_cas(
        &self,
        update: RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError> {
        self.proposals().transition_run_cas(update)
    }

    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        self.proposals().get_terminal_receipt(run_id)
    }

    fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
    ) -> Result<usize, PortError> {
        self.proposals()
            .purge_expired_with_retention(now_epoch_secs, retention_secs)
    }
}

impl ProposalQueryPort for SqliteRepository {
    fn query_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        self.proposals().query_proposals_paged(filter)
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        self.proposals()
            .list_proposal_sync_summaries_paged(kinds, cursor, limit)
    }
}

impl WorkspaceWatermarkPort for SqliteRepository {
    fn workspace_change_watermark(&self) -> Result<(u64, u64), PortError> {
        self.watermark().workspace_change_watermark()
    }
}

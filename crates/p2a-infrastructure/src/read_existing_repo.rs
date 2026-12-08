//! Read-only fallback repository & catalog/workspace guards for `read-existing` mode (`SPEC.md §3.4`).

use p2a_persistence::CURRENT_DB_MIGRATION_VERSION;
use p2a_ports::{
    ArchitectureDocument, AuditEventRecord, AuditLogPort, CancellationCheck, CatalogSyncPort,
    CatalogSyncResult, ChatHistoryRepository, ChatMessageRecord, DocumentHistoryCursor,
    DocumentRepository, DocumentSummary, DocumentVersionRecord, DocumentVersionSnapshot,
    DocumentVersionSummary, DriftIntentRepository, DriftSyncIntentRecord,
    ModelProfileMetadataRecord, ModelProfileMetadataRepository, PortError, ProposalQueryFilter,
    ProposalRecord, ProposalSyncSummary, ProposalTerminalReceipt, RunCasSpec, RuntimeRunRecord,
    RuntimeRunRepository, RuntimeRunSyncSummary, VersionRepository, WorkspaceIacFileEntry,
    WorkspaceIacFilePort, WorkspaceLeaseGuard, WorkspaceLeasePort,
};

pub(crate) struct ReadOnlyCatalogSyncGuard;

impl CatalogSyncPort for ReadOnlyCatalogSyncGuard {
    fn sync_official_aws_icons(
        &self,
        _cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncResult, PortError> {
        Err(PortError::policy_denied(
            "catalog sync is disabled in read-existing mode",
        ))
    }

    fn load_cached_catalog(&self) -> Result<Option<CatalogSyncResult>, PortError> {
        Ok(None)
    }
}

pub(crate) struct MissingWorkspaceIacGuard;

impl WorkspaceIacFilePort for MissingWorkspaceIacGuard {
    fn list_iac_files(
        &self,
        _max_files: usize,
        _max_depth: usize,
    ) -> Result<Vec<WorkspaceIacFileEntry>, PortError> {
        Ok(Vec::new())
    }

    fn read_bounded_iac_file(
        &self,
        rel_path: &str,
        _max_bytes: usize,
    ) -> Result<String, PortError> {
        Err(PortError::not_found(format!(
            "workspace directory does not exist; cannot read '{rel_path}'"
        )))
    }

    fn write_bounded_iac_file(&self, _rel_path: &str, _content: &str) -> Result<(), PortError> {
        Err(PortError::policy_denied(
            "workspace writes are disabled in read-existing mode",
        ))
    }

    fn write_iac_files_atomic(&self, _files: &[(String, String)]) -> Result<(), PortError> {
        Err(PortError::policy_denied(
            "workspace writes are disabled in read-existing mode",
        ))
    }
}

pub(crate) struct ReadOnlyWorkspaceLeaseManager;

impl WorkspaceLeasePort for ReadOnlyWorkspaceLeaseManager {
    fn try_acquire_write_lease(
        &self,
        _owner: &str,
        _now_epoch_secs: u64,
        _lease_ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, PortError> {
        Err(PortError::policy_denied(
            "workspace write lease is disabled in read-existing mode",
        ))
    }
}

enum FallbackMode {
    NotInitialized,
    MigrationRequired { current: i64 },
    FutureMigration { current: i64 },
}

pub(crate) struct ReadExistingFallbackRepo {
    mode: FallbackMode,
}

impl ReadExistingFallbackRepo {
    pub(crate) fn not_initialized() -> Self {
        Self {
            mode: FallbackMode::NotInitialized,
        }
    }

    pub(crate) fn migration_required(current: i64) -> Self {
        Self {
            mode: FallbackMode::MigrationRequired { current },
        }
    }

    pub(crate) fn future_migration(current: i64) -> Self {
        Self {
            mode: FallbackMode::FutureMigration { current },
        }
    }

    fn read_err(&self) -> Option<PortError> {
        match self.mode {
            FallbackMode::NotInitialized => None,
            FallbackMode::MigrationRequired { current } => Some(PortError::migration_required(
                format!(
                    "database schema version {current} requires migration to v{CURRENT_DB_MIGRATION_VERSION}"
                ),
            )),
            FallbackMode::FutureMigration { current } => Some(PortError::invalid_input(format!(
                "PERSISTENCE_FUTURE_MIGRATION: database schema version {current} is newer than v{CURRENT_DB_MIGRATION_VERSION}"
            ))),
        }
    }

    fn write_err(&self) -> PortError {
        self.read_err().unwrap_or_else(|| {
            PortError::policy_denied("persistence writes are disabled in read-existing mode")
        })
    }
}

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
        _receipt: &ProposalTerminalReceipt,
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

impl RuntimeRunRepository for ReadExistingFallbackRepo {
    fn save_run(&self, _run: &RuntimeRunRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn get_run(&self, _run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn list_runs(
        &self,
        _document_id: &str,
        _kind: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn purge_expired_runs(&self, _now_epoch_secs: u64) -> Result<usize, PortError> {
        Err(self.write_err())
    }

    fn list_run_sync_summaries(
        &self,
        _kind: &str,
        _limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn save_proposal(&self, _record: &ProposalRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn get_proposal(&self, _run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn transition_run_cas(
        &self,
        _update: p2a_ports::RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError> {
        Err(self.write_err())
    }

    fn query_proposals_paged(
        &self,
        _filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok((Vec::new(), None))
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        _kinds: &[&str],
        _cursor: Option<&str>,
        _limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok((Vec::new(), None))
    }

    fn get_terminal_receipt(
        &self,
        _run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn purge_expired_with_retention(
        &self,
        _now_epoch_secs: u64,
        _retention_secs: u64,
    ) -> Result<usize, PortError> {
        Err(self.write_err())
    }
}

impl DriftIntentRepository for ReadExistingFallbackRepo {
    fn save_drift_intent(&self, _intent: &DriftSyncIntentRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn update_drift_intent_state(
        &self,
        _intent_id: &str,
        _expected_state: &str,
        _new_state: &str,
        _updated_at_epoch_secs: u64,
    ) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn list_pending_drift_intents(
        &self,
        _limit: usize,
    ) -> Result<Vec<DriftSyncIntentRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn get_drift_intent(
        &self,
        _intent_id: &str,
    ) -> Result<Option<DriftSyncIntentRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn complete_drift_intent_with_run_cas(
        &self,
        _intent_id: &str,
        _expected_intent_state: &str,
        _run_cas: RunCasSpec<'_>,
        _audit_event: &AuditEventRecord,
    ) -> Result<(), PortError> {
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

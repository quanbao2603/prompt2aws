//! Pure persistence, version history, audit log, and runtime-run repository ports (`AGENTS.md` §4 & §16.0).

use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PortError;

/// Lightweight catalog entry for a stored architecture document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSummary {
    pub id: String,
    pub title: String,
    pub schema_version: u32,
    pub spec_revision: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub updated_at_epoch_secs: u64,
}

/// Metadata summary of an immutable version snapshot in `VersionRepository`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentVersionSummary {
    pub version_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub parent_version_id: Option<String>,
    pub actor: String,
    pub summary: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub created_at_epoch_secs: u64,
}

/// Input metadata for an immutable version snapshot written inside
/// [`DocumentRepository::commit_document_change_atomic`] (`P0-3`, `P1-5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentVersionRecord {
    /// Optional explicit version ID; when `None`, derived deterministically from document ID,
    /// revision, full fingerprint, and `created_at_epoch_secs`.
    pub version_id: Option<String>,
    pub parent_version_id: Option<String>,
    pub actor: String,
    pub summary: String,
    pub created_at_epoch_secs: u64,
}

/// Complete historical snapshot used for diffing and exact byte-for-byte restore.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentVersionSnapshot {
    pub meta: DocumentVersionSummary,
    pub document: ArchitectureDocument,
}

/// Redacted structured audit record (`AGENTS.md` §10 & §15.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEventRecord {
    pub event_id: String,
    pub document_id: Option<String>,
    pub actor: String,
    pub action: String,
    pub status: String,
    pub details_redacted: Value,
    pub created_at_epoch_secs: u64,
}

/// Shared runtime artifact run record (`runtime_runs` table owned by persistence for Phase 7 & 8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeRunRecord {
    pub run_id: String,
    pub document_id: String,
    pub kind: String,
    pub document_revision: u64,
    pub fingerprint: String,
    pub engine_version: String,
    pub status: String,
    pub artifact: Value,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
}

/// Lightweight summary of a `runtime_runs` row for WAL/inbox polling (never carries `artifact_json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeRunSyncSummary {
    pub run_id: String,
    pub document_id: String,
    pub kind: String,
    pub status: String,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
}

/// DB v6 unified proposal record (`runtime_runs` with `target_document_id`, nullable FK `document_id`,
/// and monotonic `state_revision` CAS).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalRecord {
    pub run_id: String,
    pub target_document_id: String,
    pub document_id: Option<String>,
    pub is_pre_document_draft: bool,
    pub kind: String,
    pub document_revision: u64,
    pub fingerprint: String,
    pub engine_version: String,
    pub status: String,
    pub state_revision: u64,
    pub artifact: Value,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
    pub updated_at_epoch_secs: Option<u64>,
}

/// DB v6 lightweight sync summary for multi-kind WAL/inbox polling (never carries `artifact_json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalSyncSummary {
    pub run_id: String,
    pub target_document_id: String,
    pub is_pre_document_draft: bool,
    pub kind: String,
    pub status: String,
    pub state_revision: u64,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
}

/// Paged query filter for `RuntimeRunRepository::query_proposals_paged`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalQueryFilter {
    pub document_id: Option<String>,
    pub kinds: Option<Vec<String>>,
    pub statuses: Option<Vec<String>>,
    pub include_terminal: bool,
    pub include_receipts: bool,
    pub cursor: Option<String>,
    pub limit: usize,
}

/// Durable redacted terminal receipt surviving `ON DELETE CASCADE` (`proposal_terminal_receipts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalTerminalReceipt {
    pub run_id: String,
    pub target_document_id: String,
    pub kind: String,
    pub terminal_status: String,
    pub state_revision: u64,
    pub proposer_actor: String,
    pub reviewer_actor: Option<String>,
    pub executor_actor: Option<String>,
    pub summary_redacted: String,
    pub result_metadata_json: Value,
    pub created_at_epoch_secs: u64,
    pub decided_at_epoch_secs: u64,
    pub retain_until_epoch_secs: u64,
}

/// Atomic CAS update descriptor for `RuntimeRunRepository::transition_run_cas`.
#[derive(Debug, Clone)]
pub struct RunStateCasUpdate<'a> {
    pub run_id: &'a str,
    pub expected_status: &'a str,
    pub expected_state_revision: u64,
    pub new_status: &'a str,
    pub updated_artifact: Option<&'a Value>,
    pub now_epoch_secs: u64,
    pub audit_event: Option<&'a AuditEventRecord>,
    pub terminal_receipt: Option<&'a ProposalTerminalReceipt>,
}

/// Atomic `runtime_runs` CAS transition spec paired with document commit/delete transactions (`ADR-013`).
#[derive(Debug, Clone)]
pub struct RunCasSpec<'a> {
    pub run_id: &'a str,
    pub expected_status: &'a str,
    pub expected_state_revision: u64,
    pub new_status: &'a str,
    pub now_epoch_secs: u64,
    pub terminal_receipt: Option<&'a ProposalTerminalReceipt>,
}

/// Durable multi-file drift sync intent record (`drift_sync_intents` table).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriftSyncIntentRecord {
    pub intent_id: String,
    pub proposal_id: String,
    pub document_id: String,
    pub direction: String,
    pub target_rel_path: String,
    pub expected_state_revision: u64,
    pub bundle_manifest_json: Value,
    pub intent_state: String,
    pub created_at_epoch_secs: u64,
    pub updated_at_epoch_secs: u64,
}

/// Persistent redacted per-document AI chat message record (`ai_chat_messages` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessageRecord {
    pub message_id: String,
    pub document_id: String,
    pub role: String,
    pub content_redacted: String,
    pub proposal_id: Option<String>,
    pub model_id: Option<String>,
    pub created_at: u64,
}

/// Optimistic-concurrency document repository (`AGENTS.md` §16.0).
pub trait DocumentRepository: Send + Sync {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError>;

    /// Saves `doc` using compare-and-swap on `expected_revision`:
    /// - `None` creates a new document (conflicts if `doc.meta.id` already exists).
    /// - `Some(rev)` requires the stored revision to equal `rev`, otherwise returns `PortErrorCategory::Conflict`.
    fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError>;

    /// Atomically commits a document mutation together with an optional immutable version snapshot,
    /// optional redacted audit event, and optional `runtime_runs` status CAS transition inside ONE
    /// atomic persistence transaction (`P0-3`, `P1-5`, `AGENTS.md` §16.0).
    ///
    /// `run_cas`, when provided as `(run_id, expected_status, new_status, updated_at_epoch_secs)`,
    /// atomically transitions `runtime_runs` only when its current status equals `expected_status`,
    /// rolling back the entire commit on any CAS conflict.
    fn commit_document_change_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<DocumentSummary, PortError>;

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError>;

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError>;

    /// DB v6 atomic document commit supporting pre-document draft linking (`expected_rev == None`),
    /// `state_revision` CAS on `runtime_runs`, and durable `proposal_terminal_receipts` (`ADR-013`).
    fn commit_document_change_with_cas_v6(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        let legacy_cas =
            run_cas.map(|c| (c.run_id, c.expected_status, c.new_status, c.now_epoch_secs));
        self.commit_document_change_atomic(
            doc,
            expected_rev,
            version_snapshot,
            audit_event,
            legacy_cas,
        )
    }

    /// Atomically verifies `expected_revision`, persists durable `proposal_terminal_receipts` and
    /// `audit_events` BEFORE cascade, optionally CAS-checks `runtime_runs`, and deletes `documents`
    /// inside a single `BEGIN IMMEDIATE` transaction (`ADR-013`).
    fn delete_document_with_receipt_atomic(
        &self,
        _expected_revision: u64,
        _id: &str,
        _audit_event: &AuditEventRecord,
        _run_cas: Option<RunCasSpec<'_>>,
        _receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "delete_document_with_receipt_atomic requires DB v6 repository",
        ))
    }
}

/// Immutable version-history repository supporting undo/redo and non-destructive restore.
pub trait VersionRepository: Send + Sync {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError>;

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError>;

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError>;

    /// Restores a historical snapshot onto `document_id` atomically when stored revision equals
    /// `expected_revision`, creating a NEW head version without deleting prior history.
    fn restore_version(
        &self,
        expected_revision: u64,
        document_id: &str,
        version_id: &str,
        actor: &str,
        now_epoch_secs: u64,
    ) -> Result<(ArchitectureDocument, DocumentVersionSummary), PortError>;
}

/// Redacted audit-trail port (`AGENTS.md` §15.8).
pub trait AuditLogPort: Send + Sync {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError>;
    fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError>;
}

/// Out-of-document runtime artifact repository (discovery previews, pricing, simulation runs).
pub trait RuntimeRunRepository: Send + Sync {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError>;
    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError>;
    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError>;

    /// Deletes runtime runs whose `expires_at_epoch_secs` is `<= now_epoch_secs` (Refactor R4).
    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError>;

    /// Lists lightweight run summaries by `kind` ordered newest-first, never loading `artifact_json`.
    fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError>;

    fn save_proposal(&self, _record: &ProposalRecord) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "save_proposal requires DB v6 repository",
        ))
    }

    fn get_proposal(&self, _run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        Err(PortError::not_supported(
            "get_proposal requires DB v6 repository",
        ))
    }

    fn transition_run_cas(
        &self,
        _update: RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError> {
        Err(PortError::not_supported(
            "transition_run_cas requires DB v6 repository",
        ))
    }

    fn query_proposals_paged(
        &self,
        _filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        Err(PortError::not_supported(
            "query_proposals_paged requires DB v6 repository",
        ))
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        _kinds: &[&str],
        _cursor: Option<&str>,
        _limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        Err(PortError::not_supported(
            "list_proposal_sync_summaries_paged requires DB v6 repository",
        ))
    }

    fn get_terminal_receipt(
        &self,
        _run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        Err(PortError::not_supported(
            "get_terminal_receipt requires DB v6 repository",
        ))
    }

    fn purge_expired_with_retention(
        &self,
        _now_epoch_secs: u64,
        _retention_secs: u64,
    ) -> Result<usize, PortError> {
        Err(PortError::not_supported(
            "purge_expired_with_retention requires DB v6 repository",
        ))
    }
}

/// Durable intent repository for two-phase filesystem + SQLite `drift_sync` recovery (`ADR-013`).
pub trait DriftIntentRepository: Send + Sync {
    fn save_drift_intent(&self, intent: &DriftSyncIntentRecord) -> Result<(), PortError>;
    fn update_drift_intent_state(
        &self,
        intent_id: &str,
        expected_state: &str,
        new_state: &str,
        updated_at_epoch_secs: u64,
    ) -> Result<(), PortError>;
    fn list_pending_drift_intents(
        &self,
        limit: usize,
    ) -> Result<Vec<DriftSyncIntentRecord>, PortError>;
    fn get_drift_intent(&self, intent_id: &str)
        -> Result<Option<DriftSyncIntentRecord>, PortError>;
    fn complete_drift_intent_with_run_cas(
        &self,
        intent_id: &str,
        expected_intent_state: &str,
        run_cas: RunCasSpec<'_>,
        audit_event: &AuditEventRecord,
    ) -> Result<(), PortError>;
}

/// Per-document redacted AI conversation history repository (`AGENTS.md` §7.3 & Wave U3).
pub trait ChatHistoryRepository: Send + Sync {
    fn append_message(&self, msg: &ChatMessageRecord) -> Result<(), PortError>;
    fn list_messages(
        &self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, PortError>;
    fn clear_messages(&self, document_id: &str) -> Result<usize, PortError>;
}

pub use crate::persistence_iac::{
    WorkspaceIacFileEntry, WorkspaceIacFilePort, MAX_IAC_DIR_DEPTH, MAX_IAC_FILE_BYTES,
    MAX_IAC_LIST_FILES,
};

/// Default single-writer workspace lease TTL in seconds (`ADR-017`).
pub const DEFAULT_WORKSPACE_LEASE_TTL_SECS: u64 = 60;

/// Metadata describing an active single-writer workspace lease (`ADR-017`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceLeaseInfo {
    pub owner: String,
    pub owner_token: String,
    pub acquired_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
}

/// Object-safe RAII inner handle released when [`WorkspaceLeaseGuard`] drops.
pub trait WorkspaceLeaseHandle: Send + Sync + std::fmt::Debug {
    fn info(&self) -> &WorkspaceLeaseInfo;
}

/// RAII single-writer workspace lease guard (`ADR-017`).
#[derive(Debug)]
pub struct WorkspaceLeaseGuard {
    handle: Box<dyn WorkspaceLeaseHandle>,
}

impl WorkspaceLeaseGuard {
    pub fn new(handle: Box<dyn WorkspaceLeaseHandle>) -> Self {
        Self { handle }
    }

    pub fn info(&self) -> &WorkspaceLeaseInfo {
        self.handle.info()
    }
}

/// Single-owner workspace write lease port shared across CLI, Web Server, MCP, and Desktop (`ADR-017`).
pub trait WorkspaceLeasePort: Send + Sync {
    /// Attempts a non-blocking acquisition of the exclusive workspace write lease.
    ///
    /// Implementations MUST NOT block waiting for an active writer; contention MUST fail
    /// immediately with `PortErrorCategory::Conflict` (`PORT_LOCK_BUSY`).
    fn try_acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, PortError>;
}

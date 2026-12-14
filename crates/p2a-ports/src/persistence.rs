//! Pure persistence, version history, audit log, chat history, and workspace lease ports
//! (`AGENTS.md` §4 & §16.0).

use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PortError;

pub use crate::persistence_iac::{
    WorkspaceIacFileEntry, WorkspaceIacFilePort, MAX_IAC_DIR_DEPTH, MAX_IAC_FILE_BYTES,
    MAX_IAC_LIST_FILES,
};
pub use crate::persistence_runs::{
    DriftIntentRepository, DriftSyncIntentRecord, ProposalQueryFilter, ProposalRecord,
    ProposalSyncSummary, ProposalTerminalReceipt, RunCasSpec, RunStateCasUpdate, RuntimeRunRecord,
    RuntimeRunRepository, RuntimeRunSyncSummary,
};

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

/// Maximum number of version IDs retained in `document_history_cursor.redo_stack` (`F-R17-06`).
pub const MAX_REDO_STACK: usize = 100;

/// Persistent logical undo/redo cursor per document (`document_history_cursor` table, DB v7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentHistoryCursor {
    pub document_id: String,
    pub current_version_id: Option<String>,
    pub redo_stack: Vec<String>,
}

impl DocumentHistoryCursor {
    /// Truncates oldest tail entries beyond [`MAX_REDO_STACK`] so `redo_stack_json` stays bounded.
    pub fn clamp_redo_stack(&mut self) {
        if self.redo_stack.len() > MAX_REDO_STACK {
            self.redo_stack.truncate(MAX_REDO_STACK);
        }
    }
}

/// Document version list combined with persistent logical undo/redo cursor state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentHistoryState {
    pub versions: Vec<DocumentVersionSummary>,
    pub current_version_id: Option<String>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub redo_count: usize,
    pub undo_target_version_id: Option<String>,
    pub redo_target_version_id: Option<String>,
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
    ) -> Result<DocumentSummary, PortError>;

    /// Atomically verifies `expected_revision`, persists durable `proposal_terminal_receipts` and
    /// `audit_events` BEFORE cascade, optionally CAS-checks `runtime_runs`, and deletes `documents`
    /// inside a single `BEGIN IMMEDIATE` transaction (`ADR-013`).
    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError>;

    /// Atomically updates `documents`, `document_history_cursor`, and `audit_events` for logical
    /// Undo/Redo without inserting a duplicate `document_versions` snapshot (`F-R17-06`, DB v7).
    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        next_cursor: &DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError>;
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

    /// Reads the persisted logical undo/redo cursor (`document_history_cursor`, DB v7) for `document_id`.
    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<DocumentHistoryCursor>, PortError>;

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

/// Lightweight O(1) WAL/SQLite change watermark port for watcher loops (`M-P1-4`).
pub trait WorkspaceWatermarkPort: Send + Sync {
    /// Returns `(external_data_version, local_write_epoch)` without scanning document or proposal tables.
    fn workspace_change_watermark(&self) -> Result<(u64, u64), PortError>;
}

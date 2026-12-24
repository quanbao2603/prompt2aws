//! Pure persistence, version history, audit log, chat history, and workspace lease ports
//! (`AGENTS.md` §4 & §16.0).

use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};

use crate::error::PortError;

pub use crate::persistence_runs::{
    DriftIntentRepository, DriftSyncIntentRecord, ProposalLifecyclePort, ProposalQueryFilter,
    ProposalQueryPort, ProposalRecord, ProposalSyncSummary, ProposalTerminalReceipt, RunCasSpec,
    RunStateCasUpdate, RuntimeRunRecord, RuntimeRunStore, RuntimeRunSyncSummary,
};
pub use crate::runtime_workspace::{
    WorkspaceFileReadPort, WorkspaceRuntimeDescriptor, WorkspaceRuntimeDescriptorPort,
    WorkspaceWaiverPort, WorkspaceWaiverRecord,
};

/// Hard limit for bounded workspace IaC reads/writes (`WL-5` / 5C).
pub const MAX_IAC_FILE_BYTES: usize = 512 * 1024;
/// Maximum workspace IaC file entries returned in a single listing (`WL-5` / 5C).
pub const MAX_IAC_LIST_FILES: usize = 200;
/// Maximum relative directory depth scanned in workspace IaC listing (`WL-5` / 5C).
pub const MAX_IAC_DIR_DEPTH: usize = 6;

/// Metadata entry for an allowlisted workspace IaC file (100% pure `&str`/`String`, zero OS dependencies).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceIacFileEntry {
    pub rel_path: String,
    pub size_bytes: u64,
    pub extension: String,
}

/// Workspace-bounded read-only IaC file access port (`AGENTS.md` §15.5, `ADR-023`).
pub trait WorkspaceIacReader: Send + Sync {
    /// Enumerates workspace `.tf`, `.tfvars`, `.yaml`, `.yml`, `.json` files under symlink/size/depth caps.
    fn list_iac_files(
        &self,
        max_files: usize,
        max_depth: usize,
    ) -> Result<Vec<WorkspaceIacFileEntry>, PortError>;

    /// Reads one bounded workspace-relative IaC file up to `max_bytes`.
    fn read_bounded_iac_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError>;
}

/// Workspace-bounded atomic IaC writer port (`ADR-017`, `F-R17-11`, `ADR-023`).
pub trait WorkspaceIacWriter: Send + Sync {
    /// Atomically stages, fsyncs, and promotes one or more workspace IaC files with backup & full
    /// rollback on error (`ADR-017`, `F-R17-11`: required method, zero silent sequential fallback).
    fn write_iac_files_atomic(&self, files: &[(String, String)]) -> Result<(), PortError>;
}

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

pub use crate::runtime_workspace::AuditEventRecord;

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

/// Read-only document repository (`ADR-023`).
pub trait DocumentReadPort: Send + Sync {
    /// Loads a canonical document by ID if present.
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError>;

    /// Lists lightweight summaries of all persisted documents.
    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError>;
}

/// Optimistic-concurrency document write & atomic proposal commit port (`AGENTS.md` §16.0, `ADR-023`).
pub trait DocumentWritePort: Send + Sync {
    /// Atomically commits a document mutation with CAS on `expected_rev`, optional immutable version
    /// snapshot, optional redacted audit event, and optional DB v6 `RunCasSpec` transition (`ADR-013`, `ADR-023`).
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError>;

    /// Atomically deletes a document at `expected_revision`.
    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError>;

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
}

/// Persisted logical undo/redo cursor repository (`F-R17-06`, DB v7, `ADR-023`).
pub trait HistoryCursorPort: Send + Sync {
    /// Reads the persisted logical undo/redo cursor (`document_history_cursor`, DB v7) for `document_id`.
    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<DocumentHistoryCursor>, PortError>;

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

/// Immutable version-snapshot repository (`ADR-023`).
pub trait VersionSnapshotPort: Send + Sync {
    /// Records an immutable snapshot version for `doc`.
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError>;

    /// Lists immutable version summaries for `document_id`.
    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError>;

    /// Loads a stored immutable snapshot payload for `(document_id, version_id)`.
    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError>;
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

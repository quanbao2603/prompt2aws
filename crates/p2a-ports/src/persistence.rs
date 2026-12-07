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

/// Hard limit for bounded workspace IaC reads/writes (`WL-5` / 5C).
pub const MAX_IAC_FILE_BYTES: usize = 512 * 1024;
/// Maximum workspace IaC file entries returned in a single listing (`WL-5` / 5C).
pub const MAX_IAC_LIST_FILES: usize = 200;
/// Maximum relative directory depth scanned in workspace IaC listing (`WL-5` / 5C).
pub const MAX_IAC_DIR_DEPTH: usize = 6;

/// Metadata entry for an allowlisted workspace IaC file (100% pure `&str`/`String`, WASM-clean).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceIacFileEntry {
    pub rel_path: String,
    pub size_bytes: u64,
    pub extension: String,
}

/// Workspace-bounded IaC file access port (`AGENTS.md` §15.5, 100% pure WASM).
pub trait WorkspaceIacFilePort: Send + Sync {
    fn list_iac_files(
        &self,
        max_files: usize,
        max_depth: usize,
    ) -> Result<Vec<WorkspaceIacFileEntry>, PortError>;

    fn read_bounded_iac_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError>;

    fn write_bounded_iac_file(&self, rel_path: &str, content: &str) -> Result<(), PortError>;

    /// Atomically writes one or more workspace IaC files with backup & full rollback on error.
    fn write_iac_files_atomic(&self, files: &[(String, String)]) -> Result<(), PortError> {
        for (rel_path, content) in files {
            self.write_bounded_iac_file(rel_path, content)?;
        }
        Ok(())
    }
}

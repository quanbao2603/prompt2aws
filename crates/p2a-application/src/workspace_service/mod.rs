//! Pure application use cases for persisted documents, layout commands, and version history.
//!
//! Zero SQLite/HTTP/Tokio dependencies: interacts strictly through `p2a-ports` traits
//! (`DocumentRepository`, `VersionRepository`, `AuditLogPort`, `PolicyPort`).

mod atomic_canvas;
mod auto_layout;
mod commands;
mod container_builder;
mod destructive_diff;
mod document_lifecycle;
mod duplicate;
mod duplicate_plan;
mod element_builder;
mod history;
mod import_replace;
mod lifecycle;
mod move_parent;
mod pages;
mod proposal_commit;
mod read;
mod save_replace;
mod undo_redo;
mod version_diff;
mod version_diff_types;

pub use atomic_canvas::{
    AddElementRequest, AddElementResult, AddElementType, AutoLayoutRequest, AutoLayoutResult,
    QuickConnectFrom,
};
pub use destructive_diff::{
    replace_document_proposal_id, DestructiveDiffSummary, ReplaceDocumentPreview,
};
pub use document_lifecycle::{
    delete_document_fingerprint, delete_document_proposal_id, DeleteDocumentApprovalChallenge,
};
pub use duplicate::{
    DuplicateElementsRequest, DuplicateElementsResult, DuplicatePinRect, DuplicateSnapshotPayload,
    DuplicatedElementRef, DuplicatedElementType,
};
pub(in crate::workspace_service) use lifecycle::compute_version_id;
pub(crate) use lifecycle::next_audit_event_id;
pub use move_parent::{MoveNodeParentRequest, MoveNodeParentResult};
pub use pages::{delete_page_proposal_id, PageMutationResult};
pub use undo_redo::UndoRedoResult;
pub use version_diff::{PageVersionDiff, VersionDiffBundle, VersionDiffSummary};

use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort, DocumentRepository,
    DocumentSummary, DocumentVersionSummary, EntropySourcePort, PolicyPort, VersionRepository,
    WorkspaceLeaseGuard, WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};
use p2a_schema::ArchitectureDocument;

use crate::ApplicationError;

/// Result of applying a canvas `LayoutPatch` (guarantees `topology_fingerprint` is invariant!).
#[derive(Debug, Clone)]
pub struct ApplyLayoutCommandResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
}

/// Result of applying a manual semantic `TopologyPatch` (validates via `p2a-validator` + preserves pins).
#[derive(Debug, Clone)]
pub struct ApplyTopologyCommandResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: p2a_schema::ValidationReport,
}

/// Result of restoring a historical snapshot (always creates a new revision without deleting history).
#[derive(Debug, Clone)]
pub struct RestoreVersionResult {
    pub document: ArchitectureDocument,
    pub version: DocumentVersionSummary,
    /// Actual historical `document_revision` of the restored target version snapshot (`P0-2`).
    pub target_version_revision: u64,
}

/// Cohesive internal specification for atomic document + version + audit + optional run-CAS commits.
pub(crate) struct AtomicCommitSpec<'a> {
    pub expected_revision: Option<u64>,
    pub document: &'a ArchitectureDocument,
    pub actor: &'a ApprovalActor,
    pub summary: &'a str,
    pub parent_version_id: Option<String>,
    pub audit_action: &'a str,
    pub audit_details: serde_json::Value,
    pub run_cas: Option<(&'a str, &'a str, &'a str, u64)>,
    pub now_epoch_secs: u64,
}

/// Application service orchestrating document persistence, version history, and audit logging.
pub struct WorkspaceDocumentService<'a> {
    pub(super) docs: &'a dyn DocumentRepository,
    pub(super) versions: &'a dyn VersionRepository,
    pub(super) audit: &'a dyn AuditLogPort,
    pub(super) policy: &'a dyn PolicyPort,
    pub(super) entropy: &'a dyn EntropySourcePort,
    pub(super) workspace_lease: Option<&'a dyn WorkspaceLeasePort>,
}

impl std::fmt::Debug for WorkspaceDocumentService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceDocumentService").finish()
    }
}

impl<'a> WorkspaceDocumentService<'a> {
    pub fn new(
        docs: &'a dyn DocumentRepository,
        versions: &'a dyn VersionRepository,
        audit: &'a dyn AuditLogPort,
        policy: &'a dyn PolicyPort,
        entropy: &'a dyn EntropySourcePort,
    ) -> Self {
        Self {
            docs,
            versions,
            audit,
            policy,
            entropy,
            workspace_lease: None,
        }
    }

    pub fn with_workspace_lease(mut self, lease: &'a dyn WorkspaceLeasePort) -> Self {
        self.workspace_lease = Some(lease);
        self
    }

    pub(crate) fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.workspace_lease {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }

    /// Saves a whole document using optimistic concurrency (`expected_revision`), `DocumentLimits`,
    /// full 4-layer `ArchitectureValidator`, and semantic destructive `PolicyPort` + one-time HMAC
    /// `ApprovalTokenVerifierPort` enforcement (`F-R17-01`).
    #[allow(clippy::too_many_arguments)]
    pub fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        self.save_document_validated(
            expected_revision,
            doc,
            catalog,
            actor,
            summary,
            approval_token,
            verifier,
            now_epoch_secs,
        )
    }
}

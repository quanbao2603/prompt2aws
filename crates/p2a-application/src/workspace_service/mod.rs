//! Decomposed narrow workspace services (`S2-3`).
//!
//! Cohesive single-responsibility services:
//! - [`DocumentLifecycleService`] (sole `acquire_write_lease` owner; CRUD, save, import/replace, delete)
//! - [`PageService`] (page CRUD + limits + non-empty delete approval)
//! - [`CanvasEditService`] (layout/topology commands, atomic add/reparent/duplicate/auto-layout)
//! - [`VersionHistoryService`] (version list/snapshot/diff/restore + audit events)
//! - [`UndoRedoService`] (logical history cursor undo/redo transitions)
//! - [`ProposalBaseDocService`] & [`ProposalCommitService`] (starter/base resolution & AI proposal commit)

mod commands;
mod destructive_diff;
mod document_lifecycle;
mod duplicate_plan;
mod history;
mod import_replace;
mod lifecycle;
mod page_preview;
mod pages;
pub(crate) mod proposals;
mod requests;
pub(crate) mod sample_catalog;
pub(crate) mod sample_service;
mod save_replace;

pub use commands::{
    AddElementRequest, AddElementResult, AddElementType, AutoLayoutRequest, AutoLayoutResult,
    CanvasEditService, MoveNodeParentRequest, MoveNodeParentResult, QuickConnectFrom,
};
pub(crate) use destructive_diff::count_container_descendants;
pub use destructive_diff::{
    replace_document_proposal_id, DestructiveDiffSummary, ReplaceDocumentPreview,
};
pub use document_lifecycle::{
    delete_document_fingerprint, delete_document_proposal_id, DeleteDocumentApprovalChallenge,
};
pub use duplicate_plan::{
    DuplicateElementsRequest, DuplicateElementsResult, DuplicatePinRect, DuplicateSnapshotPayload,
    DuplicatedElementRef, DuplicatedElementType,
};
pub use history::{PageVersionDiff, UndoRedoResult, VersionDiffBundle, VersionDiffSummary};
pub(in crate::workspace_service) use lifecycle::compute_version_id;
pub(crate) use page_preview::build_validated_page_change_preview;
pub use page_preview::{PageChangePreviewOutcome, PageChangePreviewRequest, PagePreviewAction};
pub use pages::{delete_page_proposal_id, PageMutationResult, PageService};
pub use proposals::{
    AiLongSpecRunConfig, AiLongSpecRunCoordinator, DocumentImportService, ImportYamlOrJsonOutcome,
    ImportYamlOrJsonRequest, ProposalBaseDocService, ProposalCommitService,
};
pub(crate) use requests::ValidatedDocumentCommitRequest;
pub use requests::{
    ApplyTopologyCommandRequest, CommitApprovedProposalRequest, DeleteDocumentApprovedRequest,
    DeleteDocumentWithReceiptRequest, DeletePageRequest, ImportOrReplaceDocumentRequest,
    PreviewReplaceDocumentRequest, RequestDeleteDocumentApprovalRequest, RestoreVersionRequest,
    RestoreVersionV6CasRequest, SaveDocumentRequest,
};
pub use sample_catalog::{
    list_sample_template_catalog, list_sample_template_catalog_with_catalog, SampleIconSummary,
    SampleTemplateCatalogEntry,
};
pub use sample_service::{
    CreateFromSampleRequest, SampleDocumentOutcome, SampleDocumentService, SampleTemplateSpec,
};

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, AuditLogPort, DocumentReadPort, DocumentSummary, DocumentVersionSummary,
    DocumentWritePort, EntropySourcePort, HistoryCursorPort, PolicyPort, RunCasSpec,
    VersionSnapshotPort, WorkspaceLeaseGuard, WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};

use crate::workspace_policy::audit_trail::AuditSequenceCounter;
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
    pub run_cas: Option<RunCasSpec<'a>>,
    pub now_epoch_secs: u64,
}

/// Narrow single-responsibility application service owning document CRUD, save validation,
/// import/replace, deletion receipts, and single-owner workspace write leases (`S2-3`).
#[derive(Clone)]
pub struct DocumentLifecycleService<'a> {
    pub(crate) doc_reads: &'a dyn DocumentReadPort,
    pub(crate) doc_writes: &'a dyn DocumentWritePort,
    pub(crate) history_cursor: &'a dyn HistoryCursorPort,
    pub(crate) versions: &'a dyn VersionSnapshotPort,
    pub(crate) audit: &'a dyn AuditLogPort,
    pub(crate) policy: &'a dyn PolicyPort,
    pub(crate) entropy: &'a dyn EntropySourcePort,
    pub(crate) workspace_lease: Option<&'a dyn WorkspaceLeasePort>,
    pub(crate) audit_seq: Arc<AuditSequenceCounter>,
}

impl std::fmt::Debug for DocumentLifecycleService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentLifecycleService").finish()
    }
}

impl<'a> DocumentLifecycleService<'a> {
    pub fn new(
        doc_reads: &'a dyn DocumentReadPort,
        doc_writes: &'a dyn DocumentWritePort,
        history_cursor: &'a dyn HistoryCursorPort,
        versions: &'a dyn VersionSnapshotPort,
        audit: &'a dyn AuditLogPort,
        policy: &'a dyn PolicyPort,
        entropy: &'a dyn EntropySourcePort,
    ) -> Self {
        Self {
            doc_reads,
            doc_writes,
            history_cursor,
            versions,
            audit,
            policy,
            entropy,
            workspace_lease: None,
            audit_seq: Arc::new(AuditSequenceCounter::new()),
        }
    }

    pub fn with_workspace_lease(mut self, lease: &'a dyn WorkspaceLeasePort) -> Self {
        self.workspace_lease = Some(lease);
        self
    }

    pub fn with_audit_counter(mut self, audit_seq: Arc<AuditSequenceCounter>) -> Self {
        self.audit_seq = audit_seq;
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

    pub(crate) fn load_for_cas(
        &self,
        document_id: &str,
        expected_revision: u64,
        requested_page_id: Option<&str>,
    ) -> Result<(ArchitectureDocument, usize, String), ApplicationError> {
        let Some(current) = self
            .doc_reads
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(p2a_ports::PortError::not_found(
                format!("document '{document_id}' not found"),
            )));
        };
        let current_topo_fp = fingerprint_topology(&current)?;
        if current.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: current_topo_fp.clone(),
                actual_fingerprint: current_topo_fp,
            });
        }
        let page_idx = match requested_page_id {
            Some(pid) => current
                .pages
                .iter()
                .position(|p| p.id == pid)
                .ok_or_else(|| ApplicationError::PageNotFound {
                    page_id: pid.to_string(),
                })?,
            None => {
                if current.pages.is_empty() {
                    return Err(ApplicationError::PageNotFound {
                        page_id: "<first>".to_string(),
                    });
                }
                0
            }
        };
        let page_id = current.pages[page_idx].id.clone();
        Ok((current, page_idx, page_id))
    }

    /// Saves a whole document using optimistic concurrency (`expected_revision`), `DocumentLimits`,
    /// full 4-layer `ArchitectureValidator`, and semantic destructive `PolicyPort` + `ApprovalTokenVerifierPort`.
    pub fn save_document(
        &self,
        req: SaveDocumentRequest<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        self.save_document_validated(req)
    }
}

/// Narrow single-responsibility application service owning version snapshots, diffing, and restore (`S2-3`).
#[derive(Clone)]
pub struct VersionHistoryService<'a> {
    pub(in crate::workspace_service) lifecycle: DocumentLifecycleService<'a>,
}

impl std::fmt::Debug for VersionHistoryService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VersionHistoryService").finish()
    }
}

/// Narrow single-responsibility application service owning logical Undo/Redo transitions (`S2-3`).
#[derive(Clone)]
pub struct UndoRedoService<'a> {
    pub(in crate::workspace_service) lifecycle: DocumentLifecycleService<'a>,
}

impl std::fmt::Debug for UndoRedoService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UndoRedoService").finish()
    }
}

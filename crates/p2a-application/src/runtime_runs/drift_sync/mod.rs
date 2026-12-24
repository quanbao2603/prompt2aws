//! Workspace-bounded drift comparison, approval-gated multi-file sync apply, and durable
//! recovery (`WL-5` / 5C / `ADR-013`).
//!
//! Pure core (zero OS, network, or runtime dependencies): interacts strictly with
//! `WorkspaceIacReader`, `WorkspaceIacWriter`, `ProposalLifecyclePort`, `DriftIntentRepository`,
//! `ApprovalTokenVerifierPort`, `DocumentReadPort`, and `DocumentWritePort`.

mod apply;
mod apply_diagram;
mod compare;
mod manifest;
mod proposal_builder;
mod recovery;

pub use compare::{CloudDriftCompareRequest, WebDriftCompareOutcome, WebDriftCompareRequest};

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort, DocumentReadPort,
    DocumentSummary, DocumentVersionSummary, DocumentWritePort, DriftIntentRepository,
    EntropySourcePort, HistoryCursorPort, PolicyPort, ProposalLifecyclePort, VersionSnapshotPort,
    WorkspaceIacReader, WorkspaceIacWriter, WorkspaceLeaseGuard, WorkspaceLeasePort,
    DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};
use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::catalog_service::CatalogService;
use crate::governance_service::SourceComparisonBundle;
use crate::workspace_policy::audit_trail::AuditSequenceCounter;
use crate::ApplicationError;

pub const DRIFT_SYNC_PROPOSAL_RUN_KIND: &str = "drift_sync_proposal";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriftSyncDirection {
    IacToDiagram,
    DiagramToIac,
}

impl DriftSyncDirection {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::IacToDiagram => "iac_to_diagram",
            Self::DiagramToIac => "diagram_to_iac",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DriftComparePathRequest {
    pub document_id: String,
    pub rel_path: String,
    pub source_kind: Option<String>,
    pub policy: Option<String>,
    pub actor: ApprovalActor,
    pub nonce: String,
    pub now_epoch_secs: u64,
    pub page_id: Option<String>,
}

/// Direction-bound workspace drift compare request (`MCP-5` / `CLI-5`).
#[derive(Debug, Clone)]
pub struct DriftCompareDirectionalRequest {
    pub base: DriftComparePathRequest,
    pub direction: Option<DriftSyncDirection>,
    pub target_rel_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriftComparePathOutcome {
    pub proposal_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub base_topology_fingerprint: String,
    pub source_rel_path: String,
    pub source_kind: String,
    pub source_fingerprint: String,
    pub requires_approval: bool,
    pub approval_token: ApprovalToken,
    pub comparison: SourceComparisonBundle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_content: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagram_to_iac_target_files: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct DriftSyncApplyRequest {
    pub document_id: String,
    pub direction: DriftSyncDirection,
    pub proposal_id: String,
    pub expected_document_revision: u64,
    pub base_topology_fingerprint: String,
    pub approval_token: ApprovalToken,
    pub actor: ApprovalActor,
    pub request_id: String,
    pub target_rel_path: Option<String>,
    pub now_epoch_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriftSyncApplyOutcome {
    pub proposal_id: String,
    pub direction: DriftSyncDirection,
    pub document_id: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub approval_token_id: String,
    pub committed_document: Option<ArchitectureDocument>,
    pub summary: Option<DocumentSummary>,
    pub version: Option<DocumentVersionSummary>,
    pub written_rel_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftRecoveryItem {
    pub intent_id: String,
    pub proposal_id: String,
    pub document_id: String,
    pub status: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DriftRecoveryOutcome {
    pub completed: Vec<DriftRecoveryItem>,
    #[serde(default)]
    pub rolled_back: Vec<DriftRecoveryItem>,
    pub recovery_required: Vec<DriftRecoveryItem>,
}

pub(crate) struct DriftSyncDeps<'a> {
    pub proposal_lifecycle: &'a dyn ProposalLifecyclePort,
    pub doc_reads: &'a dyn DocumentReadPort,
    pub doc_writes: &'a dyn DocumentWritePort,
    pub history_cursor: &'a dyn HistoryCursorPort,
    pub versions: &'a dyn VersionSnapshotPort,
    pub audit: &'a dyn AuditLogPort,
    pub policy: &'a dyn PolicyPort,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub catalog: &'a Arc<CatalogService>,
    pub iac_reader: &'a dyn WorkspaceIacReader,
    pub iac_writer: Option<&'a dyn WorkspaceIacWriter>,
    pub drift_intents: Option<&'a dyn DriftIntentRepository>,
    pub entropy: &'a dyn EntropySourcePort,
    pub audit_seq: &'a Arc<AuditSequenceCounter>,
    pub workspace_lease: Option<&'a dyn WorkspaceLeasePort>,
}

/// Borrowed configuration bundle for constructing a [`DriftSyncCoordinator`] without passing
/// reader/writer per-call yet.
#[derive(Clone)]
pub struct DriftCoordinatorConfig<'a> {
    pub proposal_lifecycle: &'a dyn ProposalLifecyclePort,
    pub doc_reads: &'a dyn DocumentReadPort,
    pub doc_writes: &'a dyn DocumentWritePort,
    pub history_cursor: &'a dyn HistoryCursorPort,
    pub versions: &'a dyn VersionSnapshotPort,
    pub audit: &'a dyn AuditLogPort,
    pub policy: &'a dyn PolicyPort,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub catalog: &'a Arc<CatalogService>,
    pub drift_intents: Option<&'a dyn DriftIntentRepository>,
    pub entropy: &'a dyn EntropySourcePort,
    pub audit_seq: &'a Arc<AuditSequenceCounter>,
    pub workspace_lease: Option<&'a dyn WorkspaceLeasePort>,
}

impl std::fmt::Debug for DriftCoordinatorConfig<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriftCoordinatorConfig").finish()
    }
}

/// Dedicated application coordinator owning workspace drift comparison, approval-gated
/// bi-directional apply, and intent crash recovery (`WL-5`, `ADR-013`, `ADR-017`, `S2-3`).
pub struct DriftSyncCoordinator<'a> {
    config: DriftCoordinatorConfig<'a>,
}

impl<'a> std::fmt::Debug for DriftSyncCoordinator<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriftSyncCoordinator").finish()
    }
}

impl<'a> DriftSyncCoordinator<'a> {
    pub(crate) fn new(deps: DriftSyncDepsWithoutIo<'a>) -> Self {
        Self { config: deps }
    }

    pub fn from_config(config: DriftCoordinatorConfig<'a>) -> Self {
        Self { config }
    }

    pub(crate) fn drift_deps(
        &self,
        iac_reader: &'a dyn WorkspaceIacReader,
        iac_writer: Option<&'a dyn WorkspaceIacWriter>,
    ) -> DriftSyncDeps<'a> {
        DriftSyncDeps {
            proposal_lifecycle: self.config.proposal_lifecycle,
            doc_reads: self.config.doc_reads,
            doc_writes: self.config.doc_writes,
            history_cursor: self.config.history_cursor,
            versions: self.config.versions,
            audit: self.config.audit,
            policy: self.config.policy,
            verifier: self.config.verifier,
            catalog: self.config.catalog,
            iac_reader,
            iac_writer,
            drift_intents: self.config.drift_intents,
            entropy: self.config.entropy,
            audit_seq: self.config.audit_seq,
            workspace_lease: self.config.workspace_lease,
        }
    }

    fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.config.workspace_lease {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }

    pub fn compare_drift_from_workspace_path(
        &self,
        iac_reader: &'a dyn WorkspaceIacReader,
        req: &DriftComparePathRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        self.compare_drift_directional_from_workspace_path(
            iac_reader,
            &DriftCompareDirectionalRequest {
                base: req.clone(),
                direction: None,
                target_rel_path: None,
            },
        )
    }

    pub fn compare_drift_directional_from_workspace_path(
        &self,
        iac_reader: &'a dyn WorkspaceIacReader,
        req: &DriftCompareDirectionalRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        let _lease =
            self.acquire_write_lease(&req.base.actor.audit_label(), req.base.now_epoch_secs)?;
        compare::compare_workspace_path_directional(&self.drift_deps(iac_reader, None), req)
    }

    pub fn apply_drift_sync(
        &self,
        iac_reader: &'a dyn WorkspaceIacReader,
        iac_writer: &'a dyn WorkspaceIacWriter,
        req: &DriftSyncApplyRequest,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        apply::apply_drift_sync(&self.drift_deps(iac_reader, Some(iac_writer)), req)
    }

    pub(crate) fn apply_drift_sync_with_lease(
        &self,
        iac_reader: &'a dyn WorkspaceIacReader,
        iac_writer: &'a dyn WorkspaceIacWriter,
        req: &DriftSyncApplyRequest,
        lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        apply::apply_drift_sync_with_lease(
            &self.drift_deps(iac_reader, Some(iac_writer)),
            req,
            lease,
        )
    }

    pub fn recover_drift_sync_intents(
        &self,
        iac_reader: &'a dyn WorkspaceIacReader,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<DriftRecoveryOutcome, ApplicationError> {
        recovery::recover_pending_drift_intents(
            &self.drift_deps(iac_reader, None),
            now_epoch_secs,
            limit,
        )
    }

    /// Compares pasted IaC content against a document, optionally renders preview layouts, and
    /// persists an approval-gated `drift_sync_proposal` preserving the `w_p0_5` token contract (`S2-7`).
    pub fn create_web_drift_comparison_proposal(
        &self,
        req: &WebDriftCompareRequest,
    ) -> Result<WebDriftCompareOutcome, ApplicationError> {
        let _lease = self.acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        compare::compare_and_create_web_proposal(&self.config, req)
    }

    /// Compares pasted IaC content against a document and includes rendered preview diagram layouts (`S2-7`).
    pub fn compare_drift_with_preview_diagram(
        &self,
        mut req: WebDriftCompareRequest,
    ) -> Result<WebDriftCompareOutcome, ApplicationError> {
        req.include_preview_diagram = true;
        self.create_web_drift_comparison_proposal(&req)
    }

    /// Compares a read-only discovered AWS/MiniStack document against a diagram and persists an
    /// `iac_to_diagram`-locked approval-gated proposal (never enables `diagram_to_iac` writeback).
    pub fn create_cloud_drift_comparison_proposal(
        &self,
        req: &CloudDriftCompareRequest,
    ) -> Result<WebDriftCompareOutcome, ApplicationError> {
        let _lease = self.acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        compare::compare_and_create_cloud_proposal(&self.config, req)
    }
}

pub(crate) type DriftSyncDepsWithoutIo<'a> = DriftCoordinatorConfig<'a>;

pub(crate) fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("sha256:{}", hex::encode(h.finalize()))
}

//! Workspace-bounded drift comparison, approval-gated multi-file sync apply, and durable
//! recovery (`WL-5` / 5C / `ADR-013`).
//!
//! Pure core (zero OS, network, or runtime dependencies): interacts strictly with
//! `WorkspaceIacFilePort`, `RuntimeRunRepository`, `DriftIntentRepository`,
//! `ApprovalTokenVerifierPort`, and `DocumentRepository`.

mod apply;
mod apply_diagram;
mod compare;
mod manifest;
mod recovery;

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort, DocumentRepository,
    DocumentSummary, DocumentVersionSummary, DriftIntentRepository, EntropySourcePort, PolicyPort,
    RuntimeRunRepository, VersionRepository, WorkspaceIacFilePort, WorkspaceLeaseGuard,
    WorkspaceLeasePort,
};
use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::catalog_service::CatalogService;
use crate::governance_service::SourceComparisonBundle;
use crate::runtime_run_service::RuntimeRunService;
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
    pub runs: &'a dyn RuntimeRunRepository,
    pub docs: &'a dyn DocumentRepository,
    pub versions: &'a dyn VersionRepository,
    pub audit: &'a dyn AuditLogPort,
    pub policy: &'a dyn PolicyPort,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub catalog: &'a Arc<CatalogService>,
    pub workspace_iac: &'a dyn WorkspaceIacFilePort,
    pub drift_intents: Option<&'a dyn DriftIntentRepository>,
    pub entropy: &'a dyn EntropySourcePort,
    pub workspace_lease: Option<&'a dyn WorkspaceLeasePort>,
}

impl RuntimeRunService {
    pub(crate) fn drift_deps<'a>(&'a self, iac: &'a dyn WorkspaceIacFilePort) -> DriftSyncDeps<'a> {
        DriftSyncDeps {
            runs: self.runs.as_ref(),
            docs: self.docs.as_ref(),
            versions: self.versions.as_ref(),
            audit: self.audit.as_ref(),
            policy: self.policy.as_ref(),
            verifier: self.verifier.as_ref(),
            catalog: &self.catalog,
            workspace_iac: iac,
            drift_intents: self.drift_intents.as_deref(),
            entropy: self.entropy.as_ref(),
            workspace_lease: self.workspace_lease.as_deref(),
        }
    }

    pub fn compare_drift_from_workspace_path(
        &self,
        iac: &dyn WorkspaceIacFilePort,
        req: &DriftComparePathRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        self.compare_drift_directional_from_workspace_path(
            iac,
            &DriftCompareDirectionalRequest {
                base: req.clone(),
                direction: None,
                target_rel_path: None,
            },
        )
    }

    pub fn compare_drift_directional_from_workspace_path(
        &self,
        iac: &dyn WorkspaceIacFilePort,
        req: &DriftCompareDirectionalRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        let _lease =
            self.acquire_write_lease(&req.base.actor.audit_label(), req.base.now_epoch_secs)?;
        compare::compare_workspace_path_directional(&self.drift_deps(iac), req)
    }

    pub fn apply_drift_sync(
        &self,
        iac: &dyn WorkspaceIacFilePort,
        req: &DriftSyncApplyRequest,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        apply::apply_drift_sync(&self.drift_deps(iac), req)
    }

    pub(crate) fn apply_drift_sync_with_lease(
        &self,
        iac: &dyn WorkspaceIacFilePort,
        req: &DriftSyncApplyRequest,
        lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        apply::apply_drift_sync_with_lease(&self.drift_deps(iac), req, lease)
    }

    pub fn recover_drift_sync_intents(
        &self,
        iac: &dyn WorkspaceIacFilePort,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<DriftRecoveryOutcome, ApplicationError> {
        recovery::recover_pending_drift_intents(&self.drift_deps(iac), now_epoch_secs, limit)
    }
}

pub(crate) fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("sha256:{}", hex::encode(h.finalize()))
}

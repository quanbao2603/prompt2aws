//! Shared dependency bundle for constructing `ProposalDispatchService`,
//! `ProposalDecisionService`, `ProposalPreviewService`, and `RuntimeRunRecordService` (`S2-C2`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalTokenVerifierPort, AuditLogPort, DocumentReadPort, DocumentWritePort,
    DriftIntentRepository, EntropySourcePort, HistoryCursorPort, PolicyPort, ProposalLifecyclePort,
    ProposalQueryPort, RuntimeRunStore, VersionSnapshotPort, WorkspaceLeasePort,
};

use crate::catalog_service::CatalogService;
use crate::workspace_policy::audit_trail::AuditSequenceCounter;

/// Dependency bundle for constructing single-responsibility proposal & runtime-run services
/// without wide positional constructors.
#[derive(Clone)]
pub struct ProposalServiceConfig {
    pub run_store: Arc<dyn RuntimeRunStore>,
    pub proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
    pub proposal_queries: Arc<dyn ProposalQueryPort>,
    pub doc_reads: Arc<dyn DocumentReadPort>,
    pub doc_writes: Arc<dyn DocumentWritePort>,
    pub history_cursor: Arc<dyn HistoryCursorPort>,
    pub versions: Arc<dyn VersionSnapshotPort>,
    pub audit: Arc<dyn AuditLogPort>,
    pub policy: Arc<dyn PolicyPort>,
    pub verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub catalog: Arc<CatalogService>,
    pub entropy: Arc<dyn EntropySourcePort>,
    pub audit_seq: Arc<AuditSequenceCounter>,
    pub drift_intents: Option<Arc<dyn DriftIntentRepository>>,
    pub workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
}

impl std::fmt::Debug for ProposalServiceConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalServiceConfig").finish()
    }
}

//! Unified 5-kind human decision service (`mark_approved`, `reject`, `approve_and_commit`) (`ADR-013`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalTokenVerifierPort, AuditLogPort, DocumentReadPort, DocumentWritePort,
    DriftIntentRepository, EntropySourcePort, HistoryCursorPort, PolicyPort, ProposalLifecyclePort,
    ProposalRecord, VersionSnapshotPort, WorkspaceIacReader, WorkspaceIacWriter,
    WorkspaceLeaseGuard, WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};

use super::handoff_helpers::{ensure_human_reviewer, load_proposal_for_decision};
use crate::audit_trail::AuditSequenceCounter;
use crate::catalog_service::CatalogService;
use crate::drift_sync::{DriftCoordinatorConfig, DriftSyncCoordinator};
use crate::runtime_runs::kind_registry::{ProposalKindDecisionContext, ProposalKindRegistry};
use crate::runtime_runs::proposal_dtos::{
    DecideMcpProposalRequest, DecideProposalCasRequest, McpProposalDecision,
    McpProposalDecisionOutcome,
};
use crate::workspace_service::DocumentLifecycleService;
use crate::ApplicationError;

pub(in crate::runtime_runs) struct DecisionExecutionContext<'a> {
    pub run: &'a ProposalRecord,
    pub meta: &'a super::token_helpers::DecisionMeta<'a>,
    pub expected_doc_rev: Option<u64>,
    pub decision: McpProposalDecision,
    pub lease: Option<&'a WorkspaceLeaseGuard>,
}

/// Single-responsibility service executing human-reviewer proposal decisions across all 5 kinds.
#[derive(Clone)]
pub struct ProposalDecisionService {
    pub(crate) proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
    pub(crate) doc_reads: Arc<dyn DocumentReadPort>,
    pub(crate) doc_writes: Arc<dyn DocumentWritePort>,
    pub(crate) history_cursor: Arc<dyn HistoryCursorPort>,
    pub(crate) versions: Arc<dyn VersionSnapshotPort>,
    pub(crate) audit: Arc<dyn AuditLogPort>,
    pub(crate) policy: Arc<dyn PolicyPort>,
    pub(crate) verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub(crate) catalog: Arc<CatalogService>,
    pub(crate) entropy: Arc<dyn EntropySourcePort>,
    pub(crate) audit_seq: Arc<AuditSequenceCounter>,
    pub(crate) drift_intents: Option<Arc<dyn DriftIntentRepository>>,
    pub(crate) workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
}

impl std::fmt::Debug for ProposalDecisionService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalDecisionService").finish()
    }
}

impl ProposalDecisionService {
    pub fn from_config(cfg: crate::runtime_runs::ProposalServiceConfig) -> Self {
        Self {
            proposal_lifecycle: cfg.proposal_lifecycle,
            doc_reads: cfg.doc_reads,
            doc_writes: cfg.doc_writes,
            history_cursor: cfg.history_cursor,
            versions: cfg.versions,
            audit: cfg.audit,
            policy: cfg.policy,
            verifier: cfg.verifier,
            catalog: cfg.catalog,
            entropy: cfg.entropy,
            audit_seq: cfg.audit_seq,
            drift_intents: cfg.drift_intents,
            workspace_lease: cfg.workspace_lease,
        }
    }

    pub fn with_drift_intents(mut self, drift_intents: Arc<dyn DriftIntentRepository>) -> Self {
        self.drift_intents = Some(drift_intents);
        self
    }

    pub fn with_workspace_lease(mut self, lease: Arc<dyn WorkspaceLeasePort>) -> Self {
        self.workspace_lease = Some(lease);
        self
    }

    fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.workspace_lease.as_deref() {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }

    fn lifecycle(&self) -> DocumentLifecycleService<'_> {
        DocumentLifecycleService::new(
            self.doc_reads.as_ref(),
            self.doc_writes.as_ref(),
            self.history_cursor.as_ref(),
            self.versions.as_ref(),
            self.audit.as_ref(),
            self.policy.as_ref(),
            self.entropy.as_ref(),
        )
        .with_audit_counter(Arc::clone(&self.audit_seq))
    }

    pub(crate) fn drift_coordinator(&self) -> DriftSyncCoordinator<'_> {
        DriftSyncCoordinator::new(DriftCoordinatorConfig {
            proposal_lifecycle: self.proposal_lifecycle.as_ref(),
            doc_reads: self.doc_reads.as_ref(),
            doc_writes: self.doc_writes.as_ref(),
            history_cursor: self.history_cursor.as_ref(),
            versions: self.versions.as_ref(),
            audit: self.audit.as_ref(),
            policy: self.policy.as_ref(),
            verifier: self.verifier.as_ref(),
            catalog: &self.catalog,
            drift_intents: self.drift_intents.as_deref(),
            entropy: self.entropy.as_ref(),
            audit_seq: &self.audit_seq,
            workspace_lease: self.workspace_lease.as_deref(),
        })
    }

    /// Document-scoped decision entrypoint delegating to `decide_proposal_cas`.
    pub fn decide_mcp_proposal(
        &self,
        req: DecideMcpProposalRequest,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        self.decide_proposal_cas(
            DecideProposalCasRequest {
                proposal_id: req.proposal_id,
                document_id: Some(req.document_id),
                decision: req.decision,
                reviewer_actor: req.reviewer_actor,
                expected_document_revision: req.expected_document_revision,
                expected_state_revision: None,
                now_epoch_secs: req.now_epoch_secs,
            },
            None,
        )
    }

    /// Unified 5-kind decision dispatcher enforcing human-reviewer guard, `state_revision` CAS,
    /// Edit Gate, and atomic terminal receipts (`ADR-013`, `SPEC.md §3.2`).
    pub fn decide_proposal_cas(
        &self,
        req: DecideProposalCasRequest,
        workspace_iac: Option<(&dyn WorkspaceIacReader, &dyn WorkspaceIacWriter)>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        ensure_human_reviewer(&req.reviewer_actor)?;
        let lease =
            self.acquire_write_lease(&req.reviewer_actor.audit_label(), req.now_epoch_secs)?;
        let run = load_proposal_for_decision(
            self.proposal_lifecycle.as_ref(),
            &req.proposal_id,
            req.document_id.as_deref(),
        )?;
        if let Some(exp_sr) = req.expected_state_revision {
            if run.state_revision != exp_sr {
                return Err(ApplicationError::Conflict {
                    code: "PROPOSAL_STATE_CONFLICT",
                    message: format!(
                        "proposal state_revision conflict on '{}': expected {exp_sr}, found {}",
                        run.run_id, run.state_revision
                    ),
                });
            }
        }
        let status_valid = match req.decision {
            McpProposalDecision::MarkApproved { .. } => run.status == "pending_approval",
            McpProposalDecision::Reject | McpProposalDecision::ApproveAndCommit { .. } => {
                run.status == "pending_approval" || run.status == "approved_by_human"
            }
        };
        if !status_valid {
            return Err(ApplicationError::Conflict {
                code: "PROPOSAL_ALREADY_DECIDED",
                message: format!("proposal already decided (status='{}')", run.status),
            });
        }
        if run.status == "expired"
            || run
                .expires_at_epoch_secs
                .is_some_and(|exp| req.now_epoch_secs >= exp)
        {
            return Err(ApplicationError::InvalidInput {
                code: "PROPOSAL_EXPIRED",
                message: "proposal expired".to_string(),
            });
        }

        if matches!(req.decision, McpProposalDecision::Reject) {
            return self.reject_proposal_cas(&run, &req.reviewer_actor, req.now_epoch_secs);
        }

        let lifecycle = self.lifecycle();
        let Some(handler) = ProposalKindRegistry::default_registry().get(&run.kind) else {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_PROPOSAL_KIND",
                message: format!("unsupported proposal kind '{}'", run.kind),
            });
        };
        handler.decide(ProposalKindDecisionContext {
            decision_service: self,
            lifecycle: &lifecycle,
            run: &run,
            reviewer_actor: &req.reviewer_actor,
            now_epoch_secs: req.now_epoch_secs,
            expected_doc_rev: req.expected_document_revision,
            decision: req.decision,
            lease: lease.as_ref(),
            workspace_iac,
        })
    }
}

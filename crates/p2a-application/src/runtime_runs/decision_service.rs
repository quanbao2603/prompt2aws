//! Unified 5-kind human decision service (`mark_approved`, `reject`, `approve_and_commit`) (`ADR-013`).

use std::sync::Arc;

use p2a_ports::{
    DriftIntentRepository, WorkspaceIacReader, WorkspaceIacWriter, WorkspaceLeaseGuard,
    WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};

use super::config::ProposalServiceConfig;
use super::decisions::reject_proposal_cas;
use super::handoff_helpers::{ensure_human_reviewer, load_proposal_for_decision};
use super::kind_handlers::default_proposal_kind_registry;
use super::kind_registry::ProposalKindDecisionContext;
use super::proposal_dtos::{
    DecideMcpProposalRequest, DecideProposalCasRequest, McpProposalDecision,
    McpProposalDecisionOutcome,
};
use crate::workspace_service::DocumentLifecycleService;
use crate::ApplicationError;

/// Single-responsibility service executing human-reviewer proposal decisions across all 5 kinds.
#[derive(Clone)]
pub struct ProposalDecisionService {
    pub(crate) cfg: ProposalServiceConfig,
}

impl std::fmt::Debug for ProposalDecisionService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalDecisionService").finish()
    }
}

impl ProposalDecisionService {
    pub fn from_config(cfg: ProposalServiceConfig) -> Self {
        Self { cfg }
    }

    pub fn with_drift_intents(mut self, drift_intents: Arc<dyn DriftIntentRepository>) -> Self {
        self.cfg.drift_intents = Some(drift_intents);
        self
    }

    pub fn with_workspace_lease(mut self, lease: Arc<dyn WorkspaceLeasePort>) -> Self {
        self.cfg.workspace_lease = Some(lease);
        self
    }

    fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.cfg.workspace_lease.as_deref() {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }

    fn lifecycle(&self) -> DocumentLifecycleService<'_> {
        DocumentLifecycleService::new(
            self.cfg.doc_reads.as_ref(),
            self.cfg.doc_writes.as_ref(),
            self.cfg.history_cursor.as_ref(),
            self.cfg.versions.as_ref(),
            self.cfg.audit.as_ref(),
            self.cfg.policy.as_ref(),
            self.cfg.entropy.as_ref(),
        )
        .with_audit_counter(Arc::clone(&self.cfg.audit_seq))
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
            self.cfg.proposal_lifecycle.as_ref(),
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
            return reject_proposal_cas(&self.cfg, &run, &req.reviewer_actor, req.now_epoch_secs);
        }

        let lifecycle = self.lifecycle();
        let Some(handler) = default_proposal_kind_registry().get(&run.kind) else {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_PROPOSAL_KIND",
                message: format!("unsupported proposal kind '{}'", run.kind),
            });
        };
        handler.decide(ProposalKindDecisionContext {
            config: &self.cfg,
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

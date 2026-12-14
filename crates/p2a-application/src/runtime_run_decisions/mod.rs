//! Unified 5-kind human decision CAS (`mark_approved`, `reject`, `approve_and_commit`) (`ADR-013`).

mod drift_ai;
mod restore_delete;

pub(crate) use drift_ai::{is_create_only_proposal, resolve_action_for_doc_candidate};

use p2a_ports::WorkspaceIacFilePort;

use crate::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND;
use crate::runtime_run_service::RuntimeRunService;
use crate::runtime_run_types::{
    ensure_human_reviewer, load_proposal_for_decision, DecideMcpProposalRequest,
    DecideProposalCasRequest, DecisionMeta, McpProposalDecision, McpProposalDecisionOutcome,
    MCP_DELETE_REQUEST_RUN_KIND, MCP_PROPOSAL_RUN_KIND, MCP_RESTORE_REQUEST_RUN_KIND,
};
use crate::ApplicationError;

use crate::ai_service::LONG_SPEC_PREVIEW_RUN_KIND;

impl RuntimeRunService {
    /// Legacy document-scoped decision entrypoint delegating to `decide_proposal_cas`.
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
        workspace_iac: Option<&dyn WorkspaceIacFilePort>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        ensure_human_reviewer(&req.reviewer_actor)?;
        let lease =
            self.acquire_write_lease(&req.reviewer_actor.audit_label(), req.now_epoch_secs)?;
        let run = load_proposal_for_decision(
            self.runs.as_ref(),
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

        let ws = self.workspace();
        let meta = DecisionMeta {
            document_id: &run.target_document_id,
            proposal_id: &run.run_id,
            reviewer_actor: &req.reviewer_actor,
            now_epoch_secs: req.now_epoch_secs,
        };

        match run.kind.as_str() {
            MCP_PROPOSAL_RUN_KIND | LONG_SPEC_PREVIEW_RUN_KIND => self.decide_doc_candidate_kind(
                &ws,
                &run,
                &meta,
                req.expected_document_revision,
                req.decision,
            ),
            MCP_RESTORE_REQUEST_RUN_KIND => self.decide_restore_kind(
                &ws,
                &run,
                &meta,
                req.expected_document_revision,
                req.decision,
                lease.as_ref(),
            ),
            MCP_DELETE_REQUEST_RUN_KIND => self.decide_delete_kind(
                &ws,
                &run,
                &meta,
                req.expected_document_revision,
                req.decision,
                lease.as_ref(),
            ),
            DRIFT_SYNC_PROPOSAL_RUN_KIND => self.decide_drift_kind(
                &ws,
                &run,
                &meta,
                req.expected_document_revision,
                req.decision,
                workspace_iac,
                lease.as_ref(),
            ),
            other => Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_PROPOSAL_KIND",
                message: format!("unsupported proposal kind '{other}'"),
            }),
        }
    }
}

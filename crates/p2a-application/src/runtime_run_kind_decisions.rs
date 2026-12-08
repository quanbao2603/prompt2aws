//! Per-kind human decision execution for `mcp_restore_request`, `mcp_delete_request`,
//! and `drift_sync_proposal` (`ADR-013`).

use p2a_ports::{
    ApprovalAction, PortError, ProposalRecord, RunCasSpec, WorkspaceIacFilePort,
    WorkspaceLeaseGuard,
};
use p2a_schema::fingerprint_topology;

use crate::drift_sync::{DriftSyncApplyRequest, DriftSyncDirection, DRIFT_SYNC_PROPOSAL_RUN_KIND};
use crate::runtime_run_service::RuntimeRunService;
use crate::runtime_run_types::{
    build_terminal_receipt, load_and_check_edit_gate, resolve_decision_token, DecisionMeta,
    DecisionTokenContext, McpProposalAppliedOutcome, McpProposalCommittedOutcome,
    McpProposalDecision, McpProposalDecisionOutcome, MCP_DELETE_REQUEST_RUN_KIND,
};
use crate::workspace_service::{
    delete_document_fingerprint, delete_document_proposal_id, WorkspaceDocumentService,
};
use crate::ApplicationError;

impl RuntimeRunService {
    pub(crate) fn decide_restore_kind(
        &self,
        ws: &WorkspaceDocumentService<'_>,
        run: &ProposalRecord,
        meta: &DecisionMeta<'_>,
        expected_doc_rev: Option<u64>,
        decision: McpProposalDecision,
        lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let version_id = run
            .artifact
            .get("version_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApplicationError::InvalidInput {
                code: "CORRUPT_PROPOSAL",
                message: "missing version_id in mcp_restore_request".to_string(),
            })?;
        let (live_doc, live_fp) =
            load_and_check_edit_gate(ws, meta.document_id, run, expected_doc_rev)?;

        match decision {
            McpProposalDecision::MarkApproved { nonce } => self.mark_proposal_approved_cas(
                run,
                meta,
                ApprovalAction::RestoreVersion,
                meta.proposal_id,
                live_doc.document_revision,
                &live_fp,
                nonce,
            ),
            McpProposalDecision::ApproveAndCommit {
                approval_token,
                fallback_nonce,
            } => {
                let token = resolve_decision_token(DecisionTokenContext {
                    verifier: self.verifier.as_ref(),
                    supplied: approval_token.map(|t| *t),
                    fallback_nonce,
                    run,
                    proposal_id: meta.proposal_id,
                    action: ApprovalAction::RestoreVersion,
                    reviewer_actor: meta.reviewer_actor,
                    document_id: meta.document_id,
                    revision: live_doc.document_revision,
                    live_fp: &live_fp,
                    now_epoch_secs: meta.now_epoch_secs,
                })?;
                let receipt = build_terminal_receipt(
                    run,
                    "committed",
                    Some(meta.reviewer_actor),
                    Some(meta.reviewer_actor),
                    format!("Restored snapshot '{version_id}'"),
                    serde_json::json!({
                        "document_id": meta.document_id,
                        "restored_from_version_id": version_id,
                    }),
                    meta.now_epoch_secs,
                );
                let restored = ws.restore_version_with_v6_cas_inner(
                    meta.document_id,
                    version_id,
                    live_doc.document_revision,
                    meta.reviewer_actor,
                    &token,
                    self.verifier.as_ref(),
                    meta.now_epoch_secs,
                    Some(RunCasSpec {
                        run_id: meta.proposal_id,
                        expected_status: &run.status,
                        expected_state_revision: run.state_revision,
                        new_status: "committed",
                        now_epoch_secs: meta.now_epoch_secs,
                        terminal_receipt: Some(&receipt),
                    }),
                    Some(meta.proposal_id),
                    lease,
                )?;
                let restored_fp = fingerprint_topology(&restored.document)?;
                let full_fp = p2a_schema::fingerprint_full(&restored.document)?;
                let summary = p2a_ports::DocumentSummary {
                    id: restored.document.meta.id.clone(),
                    title: restored.document.meta.title.clone(),
                    schema_version: restored.document.schema_version,
                    spec_revision: restored.document.spec_revision.clone(),
                    document_revision: restored.document.document_revision,
                    topology_fingerprint: restored_fp,
                    full_fingerprint: full_fp,
                    updated_at_epoch_secs: meta.now_epoch_secs,
                };
                Ok(McpProposalDecisionOutcome::Committed(Box::new(
                    McpProposalCommittedOutcome {
                        proposal_id: meta.proposal_id.to_string(),
                        document: restored.document,
                        summary,
                        version: restored.version,
                        approval_token_id: token.token_id,
                    },
                )))
            }
            McpProposalDecision::Reject => Ok(McpProposalDecisionOutcome::Rejected {
                proposal_id: meta.proposal_id.to_string(),
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decide_delete_kind(
        &self,
        ws: &WorkspaceDocumentService<'_>,
        run: &ProposalRecord,
        meta: &DecisionMeta<'_>,
        expected_doc_rev: Option<u64>,
        decision: McpProposalDecision,
        lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let (live_doc, live_fp) =
            load_and_check_edit_gate(ws, meta.document_id, run, expected_doc_rev)?;
        let delete_binding_id =
            delete_document_proposal_id(meta.document_id, live_doc.document_revision);

        match decision {
            McpProposalDecision::MarkApproved { nonce } => self.mark_proposal_approved_cas(
                run,
                meta,
                ApprovalAction::DeleteDocument,
                &delete_binding_id,
                live_doc.document_revision,
                &live_fp,
                nonce,
            ),
            McpProposalDecision::ApproveAndCommit {
                approval_token,
                fallback_nonce,
            } => {
                let token = resolve_decision_token(DecisionTokenContext {
                    verifier: self.verifier.as_ref(),
                    supplied: approval_token.map(|t| *t),
                    fallback_nonce,
                    run,
                    proposal_id: &delete_binding_id,
                    action: ApprovalAction::DeleteDocument,
                    reviewer_actor: meta.reviewer_actor,
                    document_id: meta.document_id,
                    revision: live_doc.document_revision,
                    live_fp: &live_fp,
                    now_epoch_secs: meta.now_epoch_secs,
                })?;
                let receipt = build_terminal_receipt(
                    run,
                    "deleted",
                    Some(meta.reviewer_actor),
                    Some(meta.reviewer_actor),
                    format!(
                        "Deleted document '{}' (rev {})",
                        meta.document_id, live_doc.document_revision
                    ),
                    serde_json::json!({
                        "document_id": meta.document_id,
                        "deleted_revision": live_doc.document_revision,
                        "topology_fingerprint": delete_document_fingerprint(&live_doc),
                    }),
                    meta.now_epoch_secs,
                );
                let deleted_summary = ws.delete_document_with_receipt_atomic_inner(
                    live_doc.document_revision,
                    meta.document_id,
                    meta.reviewer_actor,
                    &token,
                    self.verifier.as_ref(),
                    RunCasSpec {
                        run_id: meta.proposal_id,
                        expected_status: &run.status,
                        expected_state_revision: run.state_revision,
                        new_status: "deleted",
                        now_epoch_secs: meta.now_epoch_secs,
                        terminal_receipt: None,
                    },
                    &receipt,
                    meta.now_epoch_secs,
                    lease,
                )?;
                Ok(McpProposalDecisionOutcome::Applied(Box::new(
                    McpProposalAppliedOutcome {
                        proposal_id: meta.proposal_id.to_string(),
                        kind: MCP_DELETE_REQUEST_RUN_KIND.to_string(),
                        status: "deleted".to_string(),
                        document_id: deleted_summary.id,
                        document_revision: deleted_summary.document_revision,
                        written_rel_paths: Vec::new(),
                        summary: receipt.summary_redacted,
                    },
                )))
            }
            McpProposalDecision::Reject => Ok(McpProposalDecisionOutcome::Rejected {
                proposal_id: meta.proposal_id.to_string(),
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decide_drift_kind(
        &self,
        ws: &WorkspaceDocumentService<'_>,
        run: &ProposalRecord,
        meta: &DecisionMeta<'_>,
        expected_doc_rev: Option<u64>,
        decision: McpProposalDecision,
        workspace_iac: Option<&dyn WorkspaceIacFilePort>,
        lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let (live_doc, live_fp) =
            load_and_check_edit_gate(ws, meta.document_id, run, expected_doc_rev)?;

        match decision {
            McpProposalDecision::MarkApproved { nonce } => self.mark_proposal_approved_cas(
                run,
                meta,
                ApprovalAction::DriftSyncApply,
                meta.proposal_id,
                live_doc.document_revision,
                &live_fp,
                nonce,
            ),
            McpProposalDecision::ApproveAndCommit {
                approval_token,
                fallback_nonce,
            } => {
                let Some(iac) = workspace_iac else {
                    return Err(ApplicationError::Port(PortError::not_configured(
                        "WorkspaceIacFilePort is required to execute drift_sync_proposal",
                    )));
                };
                let dir_str = run
                    .artifact
                    .get("direction")
                    .and_then(|v| v.as_str())
                    .unwrap_or("iac_to_diagram");
                let direction = match dir_str {
                    "diagram_to_iac" => DriftSyncDirection::DiagramToIac,
                    "iac_to_diagram" => DriftSyncDirection::IacToDiagram,
                    other => {
                        return Err(ApplicationError::InvalidInput {
                            code: "DRIFT_DIRECTION_REQUIRED",
                            message: format!(
                                "drift proposal '{}' has ambiguous direction '{other}'; use sync apply with explicit direction",
                                run.run_id
                            ),
                        });
                    }
                };
                let token = resolve_decision_token(DecisionTokenContext {
                    verifier: self.verifier.as_ref(),
                    supplied: approval_token.map(|t| *t),
                    fallback_nonce,
                    run,
                    proposal_id: meta.proposal_id,
                    action: ApprovalAction::DriftSyncApply,
                    reviewer_actor: meta.reviewer_actor,
                    document_id: meta.document_id,
                    revision: live_doc.document_revision,
                    live_fp: &live_fp,
                    now_epoch_secs: meta.now_epoch_secs,
                })?;
                let outcome = self.apply_drift_sync_with_lease(
                    iac,
                    &DriftSyncApplyRequest {
                        document_id: meta.document_id.to_string(),
                        direction,
                        proposal_id: meta.proposal_id.to_string(),
                        expected_document_revision: live_doc.document_revision,
                        base_topology_fingerprint: live_fp,
                        approval_token: token,
                        actor: meta.reviewer_actor.clone(),
                        request_id: format!("decide-drift-{}", meta.now_epoch_secs),
                        target_rel_path: run
                            .artifact
                            .get("target_rel_path")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        now_epoch_secs: meta.now_epoch_secs,
                    },
                    lease,
                )?;
                if let (Some(doc), Some(summary), Some(version)) =
                    (outcome.committed_document, outcome.summary, outcome.version)
                {
                    Ok(McpProposalDecisionOutcome::Committed(Box::new(
                        McpProposalCommittedOutcome {
                            proposal_id: outcome.proposal_id,
                            document: doc,
                            summary,
                            version,
                            approval_token_id: outcome.approval_token_id,
                        },
                    )))
                } else {
                    Ok(McpProposalDecisionOutcome::Applied(Box::new(
                        McpProposalAppliedOutcome {
                            proposal_id: outcome.proposal_id,
                            kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
                            status: "applied".to_string(),
                            document_id: outcome.document_id,
                            document_revision: outcome.document_revision,
                            written_rel_paths: outcome.written_rel_paths,
                            summary: "Applied Diagram -> IaC drift bundle".to_string(),
                        },
                    )))
                }
            }
            McpProposalDecision::Reject => Ok(McpProposalDecisionOutcome::Rejected {
                proposal_id: meta.proposal_id.to_string(),
            }),
        }
    }
}

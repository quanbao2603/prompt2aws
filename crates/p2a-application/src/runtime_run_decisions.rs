//! Unified 5-kind human decision CAS (`mark_approved`, `reject`, `approve_and_commit`) (`ADR-013`).

use p2a_ports::{
    ApprovalAction, ApprovalActor, AuditEventRecord, ProposalRecord, RunCasSpec, RunStateCasUpdate,
    WorkspaceIacFilePort,
};
use p2a_schema::{canonicalize_document, fingerprint_topology};

use crate::ai_service::LONG_SPEC_PREVIEW_RUN_KIND;
use crate::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND;
use crate::runtime_run_service::RuntimeRunService;
use crate::runtime_run_types::{
    build_terminal_receipt, ensure_human_reviewer, extract_and_validate_proposed_doc,
    extract_patch_summary, load_and_check_edit_gate, load_proposal_for_decision,
    resolve_decision_token, DecideMcpProposalRequest, DecideProposalCasRequest, DecisionMeta,
    DecisionTokenContext, McpProposalCommittedOutcome, McpProposalDecision,
    McpProposalDecisionOutcome, MCP_DELETE_REQUEST_RUN_KIND, MCP_PROPOSAL_RUN_KIND,
    MCP_RESTORE_REQUEST_RUN_KIND,
};
use crate::workspace_service::{next_audit_event_id, AtomicCommitSpec, WorkspaceDocumentService};
use crate::ApplicationError;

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
            ),
            MCP_DELETE_REQUEST_RUN_KIND => self.decide_delete_kind(
                &ws,
                &run,
                &meta,
                req.expected_document_revision,
                req.decision,
            ),
            DRIFT_SYNC_PROPOSAL_RUN_KIND => self.decide_drift_kind(
                &ws,
                &run,
                &meta,
                req.expected_document_revision,
                req.decision,
                workspace_iac,
            ),
            other => Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_PROPOSAL_KIND",
                message: format!("unsupported proposal kind '{other}'"),
            }),
        }
    }

    fn reject_proposal_cas(
        &self,
        run: &ProposalRecord,
        reviewer: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let reviewer_label = reviewer.audit_label();
        let mut updated_artifact = run.artifact.clone();
        if let Some(obj) = updated_artifact.as_object_mut() {
            obj.insert(
                "rejected_by".to_string(),
                serde_json::Value::String(reviewer_label.clone()),
            );
            obj.insert(
                "rejected_at_epoch_secs".to_string(),
                serde_json::Value::Number(now_epoch_secs.into()),
            );
        }
        let audit_event = AuditEventRecord {
            event_id: next_audit_event_id(
                Some(&run.target_document_id),
                &reviewer_label,
                "reject_proposal",
                now_epoch_secs,
            ),
            document_id: Some(run.target_document_id.clone()),
            actor: reviewer_label,
            action: "reject_proposal".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "proposal_id": run.run_id,
                "kind": run.kind,
                "state_revision": run.state_revision.saturating_add(1),
            }),
            created_at_epoch_secs: now_epoch_secs,
        };
        let summary_text = extract_patch_summary(&run.artifact, &format!("Rejected {}", run.kind));
        let receipt = build_terminal_receipt(
            run,
            "rejected",
            Some(reviewer),
            None,
            summary_text,
            serde_json::json!({ "document_id": run.target_document_id }),
            now_epoch_secs,
        );
        self.runs.transition_run_cas(RunStateCasUpdate {
            run_id: &run.run_id,
            expected_status: &run.status,
            expected_state_revision: run.state_revision,
            new_status: "rejected",
            updated_artifact: Some(&updated_artifact),
            now_epoch_secs,
            audit_event: Some(&audit_event),
            terminal_receipt: Some(&receipt),
        })?;
        Ok(McpProposalDecisionOutcome::Rejected {
            proposal_id: run.run_id.clone(),
        })
    }

    fn decide_doc_candidate_kind(
        &self,
        ws: &WorkspaceDocumentService<'_>,
        run: &ProposalRecord,
        meta: &DecisionMeta<'_>,
        expected_doc_rev: Option<u64>,
        decision: McpProposalDecision,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let create_only = is_create_only_proposal(ws, run)?;
        let (live_rev, live_fp, expected_cas_rev) = if create_only {
            if let Some(exp) = expected_doc_rev {
                if exp != 0 {
                    return Err(ApplicationError::EditGateConflict {
                        expected_revision: exp,
                        actual_revision: 0,
                        expected_fingerprint: run.fingerprint.clone(),
                        actual_fingerprint: run.fingerprint.clone(),
                    });
                }
            }
            if ws.open_document(meta.document_id)?.is_some() {
                return Err(ApplicationError::Conflict {
                    code: "DOC_ALREADY_EXISTS",
                    message: format!("document '{}' already exists", meta.document_id),
                });
            }
            (0u64, run.fingerprint.clone(), None)
        } else {
            let (live_doc, fp) =
                load_and_check_edit_gate(ws, meta.document_id, run, expected_doc_rev)?;
            (
                live_doc.document_revision,
                fp,
                Some(live_doc.document_revision),
            )
        };

        let mut next_doc = extract_and_validate_proposed_doc(&self.catalog, run)?;
        let action = resolve_action_for_doc_candidate(run, create_only);

        match decision {
            McpProposalDecision::MarkApproved { nonce } => self.mark_proposal_approved_cas(
                run,
                meta,
                action,
                meta.proposal_id,
                live_rev,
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
                    action,
                    reviewer_actor: meta.reviewer_actor,
                    document_id: meta.document_id,
                    revision: live_rev,
                    live_fp: &live_fp,
                    now_epoch_secs: meta.now_epoch_secs,
                })?;
                self.verifier
                    .verify_and_consume(
                        &token,
                        meta.proposal_id,
                        action,
                        &token.actor,
                        meta.document_id,
                        live_rev,
                        &live_fp,
                        meta.now_epoch_secs,
                    )
                    .map_err(|err| ApplicationError::ApprovalRejected {
                        reason: err.message,
                    })?;
                let summary_text =
                    extract_patch_summary(&run.artifact, "Approved proposal from human reviewer");
                next_doc.meta.id = meta.document_id.to_string();
                next_doc.document_revision = if create_only {
                    0
                } else {
                    live_rev.saturating_add(1)
                };
                let next_doc = canonicalize_document(&next_doc);
                let new_fp = fingerprint_topology(&next_doc)?;
                let receipt = build_terminal_receipt(
                    run,
                    "committed",
                    Some(meta.reviewer_actor),
                    Some(meta.reviewer_actor),
                    summary_text.clone(),
                    serde_json::json!({
                        "document_id": next_doc.meta.id,
                        "document_revision": next_doc.document_revision,
                        "topology_fingerprint": new_fp,
                    }),
                    meta.now_epoch_secs,
                );
                let (summary, version) = ws.commit_document_atomic_with_v6_run_cas(
                    AtomicCommitSpec {
                        expected_revision: expected_cas_rev,
                        document: &next_doc,
                        actor: meta.reviewer_actor,
                        summary: &summary_text,
                        parent_version_id: None,
                        audit_action: "commit_mcp_proposal",
                        audit_details: serde_json::json!({
                            "proposal_id": meta.proposal_id,
                            "document_revision": next_doc.document_revision,
                            "summary": summary_text
                        }),
                        run_cas: None,
                        now_epoch_secs: meta.now_epoch_secs,
                    },
                    RunCasSpec {
                        run_id: meta.proposal_id,
                        expected_status: &run.status,
                        expected_state_revision: run.state_revision,
                        new_status: "committed",
                        now_epoch_secs: meta.now_epoch_secs,
                        terminal_receipt: Some(&receipt),
                    },
                )?;
                Ok(McpProposalDecisionOutcome::Committed(Box::new(
                    McpProposalCommittedOutcome {
                        proposal_id: meta.proposal_id.to_string(),
                        document: next_doc,
                        summary,
                        version,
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
    pub(crate) fn mark_proposal_approved_cas(
        &self,
        run: &ProposalRecord,
        meta: &DecisionMeta<'_>,
        action: ApprovalAction,
        binding_proposal_id: &str,
        live_revision: u64,
        live_fp: &str,
        nonce: String,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let bound_actor = resolve_mark_approved_actor(&run.artifact, meta.reviewer_actor);
        let ttl = run
            .expires_at_epoch_secs
            .map(|exp| exp.saturating_sub(meta.now_epoch_secs).clamp(60, 86_400))
            .unwrap_or(900);
        let signed_token = WorkspaceDocumentService::issue_signed_action_token(
            binding_proposal_id,
            action,
            bound_actor,
            meta.document_id,
            live_revision,
            live_fp,
            meta.now_epoch_secs,
            ttl,
            nonce,
            self.verifier.as_ref(),
        )?;
        let mut updated_artifact = run.artifact.clone();
        if let Some(obj) = updated_artifact.as_object_mut() {
            let tok_val = serde_json::to_value(&signed_token).map_err(|e| {
                ApplicationError::InvalidInput {
                    code: "SERIALIZE_ERROR",
                    message: e.to_string(),
                }
            })?;
            obj.insert("approval_binding".to_string(), tok_val);
            obj.insert(
                "approved_by".to_string(),
                serde_json::Value::String(meta.reviewer_actor.audit_label()),
            );
            obj.insert(
                "approved_at_epoch_secs".to_string(),
                serde_json::Value::Number(meta.now_epoch_secs.into()),
            );
        }
        let reviewer_label = meta.reviewer_actor.audit_label();
        let audit_event = AuditEventRecord {
            event_id: next_audit_event_id(
                Some(meta.document_id),
                &reviewer_label,
                "mark_proposal_approved",
                meta.now_epoch_secs,
            ),
            document_id: Some(meta.document_id.to_string()),
            actor: reviewer_label,
            action: "mark_proposal_approved".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "proposal_id": meta.proposal_id,
                "kind": run.kind,
                "state_revision": run.state_revision.saturating_add(1),
            }),
            created_at_epoch_secs: meta.now_epoch_secs,
        };
        self.runs.transition_run_cas(RunStateCasUpdate {
            run_id: meta.proposal_id,
            expected_status: &run.status,
            expected_state_revision: run.state_revision,
            new_status: "approved_by_human",
            updated_artifact: Some(&updated_artifact),
            now_epoch_secs: meta.now_epoch_secs,
            audit_event: Some(&audit_event),
            terminal_receipt: None,
        })?;
        Ok(McpProposalDecisionOutcome::MarkedApproved {
            proposal_id: meta.proposal_id.to_string(),
            approval_token_id: signed_token.token_id,
        })
    }
}

pub(crate) fn is_create_only_proposal(
    ws: &WorkspaceDocumentService<'_>,
    run: &ProposalRecord,
) -> Result<bool, ApplicationError> {
    if run.is_pre_document_draft {
        return Ok(true);
    }
    if run.kind == LONG_SPEC_PREVIEW_RUN_KIND && run.document_revision == 0 {
        return Ok(ws.open_document(&run.target_document_id)?.is_none());
    }
    Ok(false)
}

pub(crate) fn resolve_action_for_doc_candidate(
    run: &ProposalRecord,
    create_only: bool,
) -> ApprovalAction {
    if !create_only
        && run
            .artifact
            .get("target_action")
            .and_then(|v| v.as_str())
            .is_some_and(|a| a == "import_overwrite")
    {
        ApprovalAction::ImportOverwrite
    } else {
        ApprovalAction::CommitAiProposal
    }
}

fn resolve_mark_approved_actor(
    artifact: &serde_json::Value,
    reviewer_actor: &ApprovalActor,
) -> ApprovalActor {
    artifact
        .get("approval_binding")
        .and_then(|v| v.get("actor"))
        .and_then(parse_approval_actor_value)
        .or_else(|| {
            artifact
                .get("proposer_actor")
                .and_then(parse_approval_actor_value)
        })
        .unwrap_or_else(|| reviewer_actor.clone())
}

fn parse_approval_actor_value(value: &serde_json::Value) -> Option<ApprovalActor> {
    if let Ok(actor) = serde_json::from_value::<ApprovalActor>(value.clone()) {
        return Some(actor);
    }
    let raw = value.as_str()?.trim();
    if let Some(client) = raw
        .strip_prefix("mcp-agent:")
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        return Some(ApprovalActor::McpAgent {
            client: client.to_string(),
        });
    }
    match raw {
        "cli-user" => Some(ApprovalActor::CliUser),
        "web-user" => Some(ApprovalActor::WebUser),
        "canvas-user" => Some(ApprovalActor::CanvasUser),
        "ai-assistant" => Some(ApprovalActor::AiAssistant),
        "system" => Some(ApprovalActor::System),
        _ => None,
    }
}

//! Shared validation, edit-gate, status evaluation, and artifact inspection helpers for proposals.

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, DocumentReadPort, ProposalLifecyclePort,
    ProposalRecord,
};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde_json::Value;

use crate::catalog_service::CatalogService;
use crate::ApplicationError;

pub(crate) fn ensure_human_reviewer(reviewer: &ApprovalActor) -> Result<(), ApplicationError> {
    if matches!(
        reviewer,
        ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
    ) {
        return Err(ApplicationError::ApprovalRejected {
            reason: format!(
                "actor '{}' cannot act as a human reviewer",
                reviewer.audit_label()
            ),
        });
    }
    Ok(())
}

pub(crate) fn is_terminal_status(status: &str) -> bool {
    matches!(status, "committed" | "applied" | "rejected" | "deleted")
}

pub(crate) fn compute_effective_status(
    status: &str,
    expires_at_epoch_secs: Option<u64>,
    now_epoch_secs: u64,
) -> String {
    if is_terminal_status(status) {
        return status.to_string();
    }
    if status == "expired" || expires_at_epoch_secs.is_some_and(|exp| now_epoch_secs >= exp) {
        "expired".to_string()
    } else {
        status.to_string()
    }
}

pub(crate) fn extract_actor_label_from_artifact(artifact: &Value) -> Option<String> {
    if let Some(s) = artifact.get("proposer_actor").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    let raw = artifact
        .get("approval_binding")
        .and_then(|t| t.get("actor"))
        .or_else(|| artifact.get("actor"))?;
    if let Ok(actor) = serde_json::from_value::<ApprovalActor>(raw.clone()) {
        return Some(actor.audit_label());
    }
    raw.as_str().map(str::to_string)
}

pub(crate) fn extract_patch_summary(artifact: &Value, fallback: &str) -> String {
    artifact
        .get("diff")
        .and_then(|d| d.get("patch_summary"))
        .and_then(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            artifact
                .get("preview")
                .and_then(|p| p.get("diff"))
                .and_then(|d| d.get("patch_summary"))
                .and_then(|s| s.as_str())
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or(fallback)
        .to_string()
}

pub(crate) fn extract_diff_flags(artifact: &Value) -> (bool, usize) {
    let diff = artifact
        .get("diff")
        .or_else(|| artifact.get("preview").and_then(|p| p.get("diff")));
    let has_destructive = diff
        .and_then(|d| d.get("has_destructive_deletes"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let affected = diff
        .and_then(|d| d.get("affected_elements"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    (has_destructive, affected)
}

pub(crate) struct PendingProposalRecordInput<'a> {
    pub proposal_id: String,
    pub document_id: String,
    pub is_pre_document_draft: bool,
    pub kind: &'a str,
    pub document_revision: u64,
    pub fingerprint: String,
    pub engine_version: String,
    pub artifact: Value,
    pub created_at_epoch_secs: u64,
    pub ttl_secs: u64,
}

pub(crate) fn build_pending_proposal_record(
    input: PendingProposalRecordInput<'_>,
) -> ProposalRecord {
    let ttl = input.ttl_secs.clamp(60, 86_400);
    ProposalRecord {
        run_id: input.proposal_id,
        target_document_id: input.document_id.clone(),
        document_id: (!input.is_pre_document_draft).then_some(input.document_id),
        is_pre_document_draft: input.is_pre_document_draft,
        kind: input.kind.to_string(),
        document_revision: input.document_revision,
        fingerprint: input.fingerprint,
        engine_version: input.engine_version,
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: input.artifact,
        created_at_epoch_secs: input.created_at_epoch_secs,
        expires_at_epoch_secs: Some(input.created_at_epoch_secs.saturating_add(ttl)),
        updated_at_epoch_secs: None,
    }
}

pub(crate) fn is_create_only_proposal(
    run: &ProposalRecord,
    supports_create_only_at_rev_zero: bool,
) -> bool {
    if run.is_pre_document_draft {
        return true;
    }
    run.document_revision == 0 && supports_create_only_at_rev_zero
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

pub(crate) fn committed_proposal_context_json(
    proposals: &dyn ProposalLifecyclePort,
    doc_reads: &dyn DocumentReadPort,
    proposal_id: &str,
    document_id: &str,
) -> Value {
    let receipt = proposals.get_terminal_receipt(proposal_id).ok().flatten();
    let live_doc = doc_reads.get_document(document_id).ok().flatten();
    let live_fp = live_doc.as_ref().and_then(|d| fingerprint_topology(d).ok());
    serde_json::json!({
        "proposal_id": proposal_id,
        "document_id": document_id,
        "status": "committed",
        "terminal_receipt": receipt,
        "live_document_revision": live_doc.as_ref().map(|d| d.document_revision),
        "live_topology_fingerprint": live_fp,
    })
}

pub(crate) fn check_approved_proposal_status(
    proposals: &dyn ProposalLifecyclePort,
    doc_reads: &dyn DocumentReadPort,
    run: &ProposalRecord,
    document_id: &str,
    now_epoch_secs: u64,
) -> Result<(), ApplicationError> {
    if run.status == "pending_approval" {
        return Err(ApplicationError::ApprovalRejected {
            reason: "proposal is pending_approval and requires explicit human approval via Local Web UI or CLI before MCP commit (self-approval is forbidden)".to_string(),
        });
    }
    if run.status == "committed" {
        let ctx = committed_proposal_context_json(proposals, doc_reads, &run.run_id, document_id);
        let rev_txt = ctx["live_document_revision"]
            .as_u64()
            .map(|r| r.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let live_fp = ctx["live_topology_fingerprint"].as_str().unwrap_or("");
        let rcpt_txt = ctx["terminal_receipt"]
            .as_object()
            .map(|r| {
                format!(
                    "decided_at={}, summary='{}'",
                    r.get("decided_at_epoch_secs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    r.get("summary_redacted")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                )
            })
            .unwrap_or_else(|| "receipt=unavailable".to_string());
        return Err(ApplicationError::Conflict {
            code: "PROPOSAL_ALREADY_COMMITTED",
            message: format!(
                "proposal '{}' is already committed ({rcpt_txt}; live_document_revision={rev_txt}, live_topology_fingerprint={live_fp})",
                run.run_id
            ),
        });
    }
    if run.status == "rejected" {
        return Err(ApplicationError::ApprovalRejected {
            reason: format!(
                "proposal '{}' was rejected by a human reviewer (status='rejected')",
                run.run_id
            ),
        });
    }
    if run.status != "approved_by_human" {
        return Err(ApplicationError::Conflict {
            code: "PROPOSAL_ALREADY_DECIDED",
            message: format!(
                "proposal '{}' is already decided (status='{}')",
                run.run_id, run.status
            ),
        });
    }
    if run
        .expires_at_epoch_secs
        .is_some_and(|exp| now_epoch_secs >= exp)
    {
        return Err(ApplicationError::ApprovalRejected {
            reason: "proposal approval token has expired".to_string(),
        });
    }
    Ok(())
}

pub(crate) fn extract_proposal_approval_token(
    run: &ProposalRecord,
) -> Result<ApprovalToken, ApplicationError> {
    let raw_tok = run
        .artifact
        .get("approval_binding")
        .or_else(|| run.artifact.get("token"))
        .cloned()
        .ok_or_else(|| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: "missing approval_binding in persisted proposal".to_string(),
        })?;
    serde_json::from_value(raw_tok).map_err(|e| ApplicationError::InvalidInput {
        code: "CORRUPT_PROPOSAL",
        message: format!("invalid approval_binding in persisted proposal: {e}"),
    })
}

pub(crate) fn insert_approval_binding(
    artifact: &mut Value,
    approval_binding: Option<ApprovalToken>,
) -> Result<(), ApplicationError> {
    if let (Some(tok), Some(obj)) = (approval_binding, artifact.as_object_mut()) {
        let tok_val = serde_json::to_value(tok).map_err(|e| ApplicationError::InvalidInput {
            code: "SERIALIZE_ERROR",
            message: e.to_string(),
        })?;
        obj.insert("approval_binding".to_string(), tok_val);
    }
    Ok(())
}

pub(crate) fn count_doc_elements(doc: &ArchitectureDocument) -> Value {
    let mut node_count = 0usize;
    let mut container_count = 0usize;
    let mut edge_count = 0usize;
    for page in &doc.pages {
        node_count = node_count.saturating_add(page.topology.nodes.len());
        container_count = container_count.saturating_add(page.topology.containers.len());
        edge_count = edge_count.saturating_add(page.topology.edges.len());
    }
    serde_json::json!({
        "page_count": doc.pages.len(),
        "node_count": node_count,
        "container_count": container_count,
        "edge_count": edge_count,
    })
}

pub(crate) fn parse_approval_actor_value(value: &Value) -> Option<ApprovalActor> {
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
        "cli-user" | "cli_user" | "CliUser" => Some(ApprovalActor::CliUser),
        "web-user" | "web_user" | "WebUser" => Some(ApprovalActor::WebUser),
        "canvas-user" | "canvas_user" | "CanvasUser" => Some(ApprovalActor::CanvasUser),
        "ai-assistant" | "ai_assistant" | "AiAssistant" => Some(ApprovalActor::AiAssistant),
        "system" | "System" => Some(ApprovalActor::System),
        _ => None,
    }
}

pub(crate) fn load_proposal_for_decision(
    proposals: &dyn ProposalLifecyclePort,
    proposal_id: &str,
    document_id: Option<&str>,
) -> Result<ProposalRecord, ApplicationError> {
    let Some(record) = proposals.get_proposal(proposal_id)? else {
        return Err(ApplicationError::NotFound {
            code: "PROPOSAL_NOT_FOUND",
            message: format!("proposal '{proposal_id}' not found"),
        });
    };
    if let Some(doc_id) = document_id {
        if record.target_document_id != doc_id {
            return Err(ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: "proposal does not match document".to_string(),
            });
        }
    }
    Ok(record)
}

pub(crate) fn load_and_check_edit_gate(
    doc_reads: &dyn DocumentReadPort,
    document_id: &str,
    run: &ProposalRecord,
    expected_revision: Option<u64>,
) -> Result<(ArchitectureDocument, String), ApplicationError> {
    let Some(live_doc) = doc_reads.get_document(document_id)? else {
        return Err(ApplicationError::NotFound {
            code: "DOC_NOT_FOUND",
            message: format!("document '{document_id}' not found"),
        });
    };
    let live_fp = fingerprint_topology(&live_doc)?;
    if let Some(exp_rev) = expected_revision {
        if live_doc.document_revision != exp_rev {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: exp_rev,
                actual_revision: live_doc.document_revision,
                expected_fingerprint: run.fingerprint.clone(),
                actual_fingerprint: live_fp,
            });
        }
    }
    if live_doc.document_revision != run.document_revision || live_fp != run.fingerprint {
        return Err(ApplicationError::EditGateConflict {
            expected_revision: run.document_revision,
            actual_revision: live_doc.document_revision,
            expected_fingerprint: run.fingerprint.clone(),
            actual_fingerprint: live_fp,
        });
    }
    Ok((live_doc, live_fp))
}

pub(crate) fn extract_and_validate_proposed_doc(
    catalog: &CatalogService,
    run: &ProposalRecord,
) -> Result<ArchitectureDocument, ApplicationError> {
    let proposed_val = run
        .artifact
        .get("proposed_doc")
        .cloned()
        .or_else(|| {
            run.artifact
                .get("preview")
                .and_then(|p| p.get("proposed_document"))
                .cloned()
        })
        .ok_or_else(|| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: "missing proposed_doc in persisted proposal".to_string(),
        })?;
    let next_doc: ArchitectureDocument =
        serde_json::from_value(proposed_val).map_err(|e| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: e.to_string(),
        })?;
    let snap = catalog.snapshot();
    let validation =
        ArchitectureValidator::new(&snap).validate(&next_doc, ValidatorOptions::default());
    if validation.has_errors() {
        return Err(ApplicationError::ValidationBlocked { report: validation });
    }
    Ok(next_doc)
}

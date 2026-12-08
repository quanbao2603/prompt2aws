//! Workspace drift comparison creating approval-gated `drift_sync_proposal` records (`ADR-013`).

use p2a_ports::{ApprovalAction, ProposalRecord, MAX_IAC_FILE_BYTES};
use p2a_schema::fingerprint_topology;

use super::{
    sha256_prefixed, DriftCompareDirectionalRequest, DriftComparePathOutcome, DriftSyncDeps,
    DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
use crate::governance_service::{parse_guardrail_policy, ArchitectureGovernanceService};
use crate::workspace_service::WorkspaceDocumentService;
use crate::ApplicationError;

pub(crate) fn compare_workspace_path_directional(
    deps: &DriftSyncDeps<'_>,
    dir_req: &DriftCompareDirectionalRequest,
) -> Result<DriftComparePathOutcome, ApplicationError> {
    let req = &dir_req.base;
    let ws = WorkspaceDocumentService::new(
        deps.docs,
        deps.versions,
        deps.audit,
        deps.policy,
        deps.entropy,
    );
    let doc = ws
        .open_document(&req.document_id)?
        .ok_or_else(|| ApplicationError::NotFound {
            code: "DOC_NOT_FOUND",
            message: format!("document '{}' not found", req.document_id),
        })?;
    let content = deps
        .workspace_iac
        .read_bounded_iac_file(&req.rel_path, MAX_IAC_FILE_BYTES)?;
    let resolved_kind = infer_source_kind(&req.rel_path, req.source_kind.as_deref(), &content);
    let policy = parse_guardrail_policy(req.policy.as_deref());
    let observed_at = format!("epoch:{}", req.now_epoch_secs);
    let comparison = ArchitectureGovernanceService::new().compare_diagram_against_iac(
        &doc,
        &resolved_kind,
        &req.rel_path,
        &content,
        policy,
        &observed_at,
    )?;

    let base_fp = fingerprint_topology(&doc)?;
    let source_fp = sha256_prefixed(content.as_bytes());
    let short_nonce: String = req.nonce.chars().take(16).collect();
    let proposal_id = format!("prop_drift_{short_nonce}");
    let approval_token = WorkspaceDocumentService::issue_signed_action_token(
        &proposal_id,
        ApprovalAction::DriftSyncApply,
        req.actor.clone(),
        &doc.meta.id,
        doc.document_revision,
        &base_fp,
        req.now_epoch_secs,
        900,
        req.nonce.clone(),
        deps.verifier,
    )?;

    let target_rel_path = dir_req
        .target_rel_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let direction_str = dir_req
        .direction
        .map(|d| d.as_str().to_string())
        .unwrap_or_else(|| "both".to_string());

    deps.runs.save_proposal(&ProposalRecord {
        run_id: proposal_id.clone(),
        target_document_id: doc.meta.id.clone(),
        document_id: Some(doc.meta.id.clone()),
        is_pre_document_draft: false,
        kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
        document_revision: doc.document_revision,
        fingerprint: base_fp.clone(),
        engine_version: "p2a-drift/2".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({
            "schema_version": 2,
            "proposer_actor": req.actor.audit_label(),
            "source_rel_path": req.rel_path,
            "source_kind": resolved_kind,
            "source_fingerprint": source_fp,
            "direction": direction_str,
            "target_rel_path": target_rel_path,
            "topology_patch": comparison.source_to_diagram_proposal.topology_patch,
            "diagram_to_iac_hcl": comparison.diagram_to_iac_proposal.proposed_hcl_preview,
            "approval_binding": approval_token,
        }),
        created_at_epoch_secs: req.now_epoch_secs,
        expires_at_epoch_secs: Some(req.now_epoch_secs.saturating_add(900)),
        updated_at_epoch_secs: None,
    })?;

    Ok(DriftComparePathOutcome {
        proposal_id,
        document_id: doc.meta.id,
        document_revision: doc.document_revision,
        base_topology_fingerprint: base_fp,
        source_rel_path: req.rel_path.clone(),
        source_kind: resolved_kind,
        source_fingerprint: source_fp,
        requires_approval: true,
        approval_token,
        comparison,
    })
}

fn infer_source_kind(rel_path: &str, explicit: Option<&str>, content: &str) -> String {
    if let Some(kind) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return kind.to_string();
    }
    let lower = rel_path.trim().to_ascii_lowercase();
    if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "cloudformation".to_string()
    } else if lower.ends_with(".json") {
        if content.contains("\"AWSTemplateFormatVersion\"") {
            "cloudformation".to_string()
        } else {
            "terraform_json".to_string()
        }
    } else {
        "terraform".to_string()
    }
}

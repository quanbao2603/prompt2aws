//! Shared leaf helpers for opening documents and persisting signed typed MCP proposals (`S4-2`).

use p2a_application::{
    CreateTypedMcpProposalRequest, DocumentQueries, ProposalSubtype, ProposalWorkflowFacade,
};
use p2a_ports::ApprovalActor;
use p2a_schema::ArchitectureDocument;
use serde_json::{json, Value};

use crate::rpc_framing::{make_hash, ToolExecError};
use crate::state::{McpEntropyView, McpPolicyView};

/// Narrow persistence slice passed to handlers that persist approval-gated proposals (`S4-2`).
pub(crate) struct ProposalPersistenceDeps<'a> {
    pub proposals: ProposalWorkflowFacade<'a>,
    pub nonce_source: McpEntropyView<'a>,
    pub actor: &'a ApprovalActor,
}

/// Request payload for persisting a signed typed MCP proposal record (eliminates `too_many_arguments`).
pub(crate) struct TypedProposalRecordInput<'a> {
    pub subtype: ProposalSubtype,
    pub is_pre_document_draft: bool,
    pub base_doc_id: &'a str,
    pub base_rev: u64,
    pub base_fp: &'a str,
    pub candidate: ArchitectureDocument,
    pub diff_val: Value,
    pub summary: &'a str,
    pub now: u64,
}

pub(crate) fn open_document_or_not_found(
    queries: &DocumentQueries<'_>,
    document_id: &str,
) -> Result<ArchitectureDocument, ToolExecError> {
    queries
        .get_document(document_id)
        .map_err(ToolExecError::from_app_err)?
        .ok_or_else(|| {
            ToolExecError::not_found(
                "DOC_NOT_FOUND",
                format!("document '{document_id}' not found"),
            )
        })
}

pub(crate) fn persist_typed_proposal_record(
    deps: &ProposalPersistenceDeps<'_>,
    input: TypedProposalRecordInput<'_>,
) -> Result<(String, Option<u64>), ToolExecError> {
    let nonce = deps.nonce_source.random_nonce_hex()?;
    let proposal_id = make_hash(
        "mcp_prop",
        &[
            input.base_doc_id,
            input.base_fp,
            &input.now.to_string(),
            input.summary,
            &nonce,
        ],
    );

    let _ = deps.proposals.purge_expired_runs(input.now);
    let record = deps
        .proposals
        .create_signed_typed_mcp_proposal(CreateTypedMcpProposalRequest {
            proposal_id,
            document_id: input.base_doc_id.to_string(),
            subtype: input.subtype,
            is_pre_document_draft: input.is_pre_document_draft,
            base_document_revision: input.base_rev,
            base_topology_fingerprint: input.base_fp.to_string(),
            proposer_actor: deps.actor.clone(),
            proposed_document: input.candidate,
            diff: input.diff_val,
            approval_binding: None,
            engine_version: format!("prompt2aws-mcp/{}", env!("CARGO_PKG_VERSION")),
            created_at_epoch_secs: input.now,
            ttl_secs: 900,
        })
        .map_err(ToolExecError::from_app_err)?;

    Ok((record.run_id, record.expires_at_epoch_secs))
}

pub(crate) fn map_proposal_execution_err(
    proposals: &ProposalWorkflowFacade<'_>,
    policy_guard: McpPolicyView<'_>,
    document_id: &str,
    proposal_id: &str,
    app_err: p2a_application::ApplicationError,
) -> ToolExecError {
    let err_code = app_err.error_code();
    if err_code == "PROPOSAL_ALREADY_COMMITTED" {
        let ctx = proposals.committed_proposal_context(proposal_id, document_id);
        return ToolExecError::from_app_err(app_err).with_recovery(
            "Proposal was already committed; inspect terminal receipt via p2a_get_proposal or live topology via p2a_get_topology instead of retrying.",
            Some("p2a_get_proposal"),
            Some(ctx),
        );
    }
    if err_code == "APPROVAL_REQUIRED" {
        let handoff = policy_guard.build_review_handoff(Some(document_id), proposal_id);
        return ToolExecError::from_app_err(app_err).with_recovery(
            "Proposal is pending human approval (Zero Self-Approval). Ask the user to approve via Local Web Canvas or CLI before executing.",
            None,
            Some(json!({
                "proposal_id": proposal_id,
                "document_id": document_id,
                "review_handoff": handoff
            })),
        );
    }
    if err_code == "UNSUPPORTED_PROPOSAL_KIND" {
        let kind_opt = proposals
            .get_proposal_record(proposal_id)
            .ok()
            .flatten()
            .map(|r| r.kind);
        let (hint, suggested) = match kind_opt.as_deref() {
            Some("mcp_restore_request") => (
                "This proposal is an mcp_restore_request; execute it via p2a_request_restore_version with 'proposal_id' instead of p2a_commit_proposal.",
                Some("p2a_request_restore_version"),
            ),
            Some("mcp_delete_request" | "drift_sync_proposal") => (
                "Delete and drift-sync proposals are executed from Local Web Canvas or CLI (`prompt2aws proposals approve`), not p2a_commit_proposal.",
                Some("p2a_get_proposal"),
            ),
            Some("mcp_proposal" | "long_spec_preview") => (
                "Topology and long-spec proposals must be committed via p2a_commit_proposal.",
                Some("p2a_commit_proposal"),
            ),
            _ => (
                "Inspect proposal kind via p2a_get_proposal and invoke the matching execution tool.",
                Some("p2a_get_proposal"),
            ),
        };
        return ToolExecError::from_app_err(app_err).with_recovery(
            hint,
            suggested,
            Some(json!({ "proposal_id": proposal_id, "kind": kind_opt })),
        );
    }
    if err_code == "APP_APPROVAL_REJECTED" || err_code == "APPROVAL_REJECTED" {
        let status_opt = proposals
            .get_proposal_record(proposal_id)
            .ok()
            .flatten()
            .map(|r| r.status);
        if status_opt.as_deref() == Some("pending_approval") {
            let handoff = policy_guard.build_review_handoff(Some(document_id), proposal_id);
            return ToolExecError::from_app_err(app_err).with_recovery(
                "Proposal is still pending_approval (Zero Self-Approval). Ask a human reviewer to approve via Local Web Canvas or CLI (`prompt2aws proposals approve`).",
                None,
                Some(json!({
                    "proposal_id": proposal_id,
                    "document_id": document_id,
                    "review_handoff": handoff
                })),
            );
        }
        return ToolExecError::from_app_err(app_err).with_recovery(
            "Proposal was rejected by a human reviewer or approval policy; inspect status via p2a_get_proposal or generate a fresh proposal.",
            Some("p2a_get_proposal"),
            Some(json!({ "proposal_id": proposal_id, "status": status_opt })),
        );
    }
    ToolExecError::from_app_err(app_err)
}

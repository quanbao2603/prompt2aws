//! Approval-gated topology patch proposal & human-approved commit MCP tools (`MCP-1`, `S4-2`).

use p2a_ai::{extract_and_parse_wire_patch, summarize_topology_patch};
use p2a_application::{
    CommitHumanApprovedProposalRequest, DocumentQueries, GovernanceDriftFacade, ProposalSubtype,
    ProposalWorkflowFacade, MCP_PROPOSAL_RUN_KIND,
};
use p2a_ports::ApprovalActor;
use p2a_schema::{
    apply_topology_patch, fingerprint_topology, ArchitectureDocument, PatchApplyOutcome,
};
use serde_json::{json, Value};

use crate::budget::{whitelist_document_summary, whitelist_version_summary};
use crate::handlers::proposal_store::{
    map_proposal_execution_err, open_document_or_not_found, persist_typed_proposal_record,
    ProposalPersistenceDeps, TypedProposalRecordInput,
};
use crate::rpc_framing::{unix_now_secs, ToolExecError};
use crate::state::McpPolicyView;
use crate::tools::{CommitProposalArgs, ProposeTopologyPatchArgs};

pub(crate) struct ProposeTopologyPatchDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub governance: GovernanceDriftFacade<'a>,
    pub persist: ProposalPersistenceDeps<'a>,
    pub policy_guard: McpPolicyView<'a>,
}

pub(crate) struct CommitProposalDeps<'a> {
    pub proposals: ProposalWorkflowFacade<'a>,
    pub policy_guard: McpPolicyView<'a>,
    pub actor: &'a ApprovalActor,
}

fn persist_typed_patch_proposal(
    deps: &ProposalPersistenceDeps<'_>,
    doc: &ArchitectureDocument,
    candidate: ArchitectureDocument,
    diff_val: Value,
    patch_summary: &str,
    now: u64,
) -> Result<(String, Option<u64>), ToolExecError> {
    let topo_fp = fingerprint_topology(doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    persist_typed_proposal_record(
        deps,
        TypedProposalRecordInput {
            subtype: ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_doc_id: &doc.meta.id,
            base_rev: doc.document_revision,
            base_fp: &topo_fp,
            candidate,
            diff_val,
            summary: patch_summary,
            now,
        },
    )
}

pub(crate) fn propose_topology_patch(
    deps: ProposeTopologyPatchDeps<'_>,
    args: ProposeTopologyPatchArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;

    let raw_patch_json = match (args.patch_json, args.patch) {
        (Some(s), None) => s,
        (None, Some(v)) => serde_json::to_string(&v).map_err(|e| {
            ToolExecError::invalid_input(
                "WIRE_FIREWALL_REJECTED",
                format!("invalid patch object: {e}"),
            )
            .with_recovery(
                "Provide a valid TopologyPatch object. Read p2a://schemas/topology-patch for the schema and 1-op examples.",
                Some("resources/read"),
                Some(json!({ "schema_uri": "p2a://schemas/topology-patch" })),
            )
        })?,
        (Some(_), Some(_)) => {
            return Err(ToolExecError::invalid_input(
                "INVALID_TOOL_ARGUMENTS",
                "provide either 'patch' or 'patch_json', not both",
            )
            .with_recovery(
                "Supply either structured 'patch' or JSON string 'patch_json'. Read p2a://schemas/topology-patch for the schema.",
                Some("resources/read"),
                Some(json!({ "schema_uri": "p2a://schemas/topology-patch" })),
            ));
        }
        (None, None) => {
            return Err(ToolExecError::invalid_input(
                "INVALID_TOOL_ARGUMENTS",
                "missing 'patch' or 'patch_json' parameter",
            )
            .with_recovery(
                "Provide either structured 'patch' or JSON string 'patch_json'. Read p2a://schemas/topology-patch for the schema and 1-op examples.",
                Some("resources/read"),
                Some(json!({ "schema_uri": "p2a://schemas/topology-patch" })),
            ));
        }
    };

    // 1. Strict wire firewall rejects coordinates, waypoints, or Draw.io XML.
    let patch = extract_and_parse_wire_patch(&raw_patch_json).map_err(|e| {
        ToolExecError::invalid_input("WIRE_FIREWALL_REJECTED", e.to_string()).with_recovery(
            "TopologyPatch failed wire firewall or schema validation (coordinates, waypoints, and Draw.io XML are forbidden). Read p2a://schemas/topology-patch for the exact schema and 1-op examples.",
            Some("resources/read"),
            Some(json!({ "schema_uri": "p2a://schemas/topology-patch" })),
        )
    })?;

    let page = doc
        .pages
        .iter()
        .find(|p| p.id == patch.target_page_id)
        .ok_or_else(|| {
            let page_ids: Vec<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
            ToolExecError::not_found(
                "PAGE_NOT_FOUND",
                format!("page '{}' not found", patch.target_page_id),
            )
            .with_recovery(
                "Specified target_page_id does not exist on this document. Pick one of available_page_ids or call p2a_list_pages.",
                Some("p2a_list_pages"),
                Some(json!({
                    "document_id": doc.meta.id,
                    "available_page_ids": page_ids
                })),
            )
        })?;
    let diff = summarize_topology_patch(page, &patch);

    // 2. Edit Gate check
    let candidate = match apply_topology_patch(&doc, &patch) {
        Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
        Ok(PatchApplyOutcome::Conflict { conflict }) => {
            return Ok(json!({
                "status": "conflict",
                "committed": false,
                "conflict": conflict
            }));
        }
        Err(err) => {
            return Err(ToolExecError::invalid_input(
                "PATCH_APPLY_ERROR",
                err.to_string(),
            ))
        }
    };

    // 3. Domain + AWS scope validation against live catalog
    let validation = deps
        .queries
        .validate_document(&candidate, Default::default());
    if validation.has_errors() {
        return Ok(json!({
            "status": "validation_failed",
            "committed": false,
            "issues": validation.issues
        }));
    }

    let now = unix_now_secs();
    let policy = deps.policy_guard.effective_policy();
    let guardrail_preview = deps
        .governance
        .preview_patch_guardrails_with_budget_policy(
            &doc,
            &patch,
            policy.governance_monthly_budget_usd,
            None,
            Vec::new(),
            now,
        )
        .map_err(ToolExecError::from_app_err)?;
    let budget_eval = &guardrail_preview.budget_evaluation;

    let diff_val = serde_json::to_value(&diff).map_err(|e| {
        ToolExecError::internal("SERIALIZE_ERROR", format!("failed serializing diff: {e}"))
    })?;
    let (proposal_id, expires_at) = persist_typed_patch_proposal(
        &deps.persist,
        &doc,
        candidate,
        diff_val,
        &patch.summary,
        now,
    )?;

    deps.policy_guard.audit(
        deps.persist.actor,
        Some(&doc.meta.id),
        "mcp_propose_topology_patch",
        "pending_approval",
        json!({
            "proposal_id": proposal_id,
            "has_destructive_deletes": diff.has_destructive_deletes
        }),
        now,
    )?;

    let review_handoff = deps
        .policy_guard
        .build_review_handoff(Some(&doc.meta.id), &proposal_id);
    Ok(json!({
        "status": "pending_approval",
        "committed": false,
        "requires_human_approval": true,
        "proposal_id": proposal_id,
        "kind": MCP_PROPOSAL_RUN_KIND,
        "proposal_subtype": "topology_patch",
        "state_revision": 0,
        "expires_at_epoch_secs": expires_at,
        "document_id": doc.meta.id,
        "base_revision": doc.document_revision,
        "diff_summary": diff.patch_summary,
        "diff": diff,
        "validation_warnings": validation.warnings().count(),
        "cost_delta": guardrail_preview.cost_delta,
        "guardrail_findings_count": guardrail_preview.proposed_review.findings.len(),
        "guardrail_passed": guardrail_preview.proposed_review.guardrail_passed,
        "effective_monthly_budget_usd": budget_eval.effective_monthly_budget_usd,
        "estimate_status": budget_eval.estimate_status,
        "budget_evaluation": budget_eval,
        "monthly_budget_estimate_enforced": budget_eval.monthly_budget_estimate_enforced,
        "monthly_budget_enforced": budget_eval.monthly_budget_enforced,
        "review_handoff": review_handoff,
        "approval_instructions": "Human approval required. Ask the user to review and approve this proposal in the prompt2aws Local Web Canvas or CLI before committing."
    }))
}

pub(crate) fn commit_proposal(
    deps: CommitProposalDeps<'_>,
    args: CommitProposalArgs,
) -> Result<Value, ToolExecError> {
    if let Some(provided_token_id) = args.approval_token_id.as_deref() {
        if deps.policy_guard.is_token_consumed(provided_token_id) {
            return Err(ToolExecError::policy_denied(
                "APPROVAL_TOKEN_REPLAY",
                "approval token has already been used (replay rejected)",
            ));
        }
    }

    let now = unix_now_secs();
    let outcome = deps
        .proposals
        .commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
            document_id: args.document_id.clone(),
            proposal_id: args.proposal_id.clone(),
            expected_document_revision: args.expected_document_revision,
            actor: deps.actor.clone(),
            approval_token_id: args.approval_token_id,
            now_epoch_secs: now,
        })
        .map_err(|e| {
            map_proposal_execution_err(
                &deps.proposals,
                deps.policy_guard,
                &args.document_id,
                &args.proposal_id,
                e,
            )
        })?;

    deps.policy_guard
        .mark_token_consumed(outcome.approval_token_id.clone());

    deps.policy_guard.audit(
        deps.actor,
        Some(&args.document_id),
        "mcp_commit_proposal",
        "committed",
        json!({
            "proposal_id": args.proposal_id,
            "version_id": outcome.version.version_id,
            "new_revision": outcome.document.document_revision
        }),
        now,
    )?;

    Ok(json!({
        "status": "committed",
        "committed": true,
        "document": whitelist_document_summary(&outcome.summary),
        "version": whitelist_version_summary(&outcome.version),
        "actor": deps.actor.audit_label()
    }))
}

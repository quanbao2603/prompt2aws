//! Approval-gated topology patch proposal & human-approved commit MCP tools (`MCP-1`, `S4-2`).

use p2a_ai::{extract_and_parse_wire_patch, summarize_topology_patch};
use p2a_application::{
    CommitHumanApprovedProposalRequest, CreateTypedMcpProposalRequest, DocumentQueries,
    GovernanceDriftFacade, ProposalSubtype, ProposalWorkflowFacade, MCP_PROPOSAL_RUN_KIND,
};
use p2a_ports::ApprovalActor;
use p2a_schema::{
    apply_topology_patch, fingerprint_topology, ArchitectureDocument, PatchApplyOutcome,
};
use serde_json::{json, Value};

use crate::handlers::documents::open_document_or_not_found;
use crate::protocol::budget::{whitelist_document_summary, whitelist_version_summary};
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::rpc_framing::{make_hash, unix_now_secs, ToolExecError};
use crate::protocol::McpEntropyHandle;
use crate::tools::{CommitProposalArgs, ProposeTopologyPatchArgs};

/// Narrow persistence slice passed to handlers that persist approval-gated proposals (`S4-2`).
pub(crate) struct ProposalPersistenceDeps<'a> {
    pub proposals: ProposalWorkflowFacade<'a>,
    pub nonce_source: &'a McpEntropyHandle,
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

pub(crate) struct ProposeTopologyPatchDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub governance: GovernanceDriftFacade<'a>,
    pub persist: ProposalPersistenceDeps<'a>,
    pub policy_guard: &'a McpPolicyGuard,
}

pub(crate) struct CommitProposalDeps<'a> {
    pub proposals: ProposalWorkflowFacade<'a>,
    pub policy_guard: &'a McpPolicyGuard,
    pub actor: &'a ApprovalActor,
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
    // NEVER return `approval_token` or `token_id` to the MCP agent.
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

pub(crate) fn map_proposal_execution_err(
    proposals: &ProposalWorkflowFacade<'_>,
    policy_guard: &McpPolicyGuard,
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

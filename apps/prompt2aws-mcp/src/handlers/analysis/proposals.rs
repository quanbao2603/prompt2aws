//! Candidate proposal target resolution, drift comparison, and 1-click Auto-Fix preview handlers.

use p2a_application::{
    DocumentQueries, GovernanceDriftFacade, ProposalSubtype, ProposalWorkflowFacade,
};
use p2a_ports::{ApprovalActor, CancellationCheck};
use p2a_schema::{apply_topology_patch, fingerprint_topology, PatchApplyOutcome};
use serde_json::{json, Value};

use super::{compare_document_with_iac, CompareWithIacInput};
use crate::budget::{measure_tool_frame_bytes, TARGET_PREVIEW_BYTES};
use crate::handlers::proposal_store::{
    open_document_or_not_found, persist_typed_proposal_record, ProposalPersistenceDeps,
    TypedProposalRecordInput,
};
use crate::rpc_framing::{unix_now_secs, ToolExecError};
use crate::state::{McpEntropyView, McpPolicyView};
use crate::tools::{CompareSourcesArgs, GetDriftReportArgs, PreviewFindingAutofixArgs};

/// Narrow dependencies for governance comparisons and autofix proposals (`S4-2`).
pub(crate) struct GovernanceProposalDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub proposals: ProposalWorkflowFacade<'a>,
    pub governance_drift: GovernanceDriftFacade<'a>,
    pub policy_guard: McpPolicyView<'a>,
    pub nonce_source: McpEntropyView<'a>,
    pub actor: &'a ApprovalActor,
}

pub(crate) fn compare_sources(
    deps: GovernanceProposalDeps<'_>,
    args: CompareSourcesArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    let (doc_id, comparison) = compare_document_with_iac(CompareWithIacInput {
        queries: &deps.queries,
        governance_drift: &deps.governance_drift,
        document_id: &args.document_id,
        source_kind: args.source_kind.as_str(),
        source_id: args.source_id,
        content: &args.content,
        guardrail_policy: args.policy.map(|p| p.as_str()),
    })?;
    let now = unix_now_secs();
    let mut proposal_id: Option<String> = None;
    let mut expires_at: Option<u64> = None;
    let mut status = "compared";
    if !comparison
        .source_to_diagram_proposal
        .topology_patch
        .operations
        .is_empty()
    {
        if let Ok(PatchApplyOutcome::Applied { document, .. }) =
            apply_topology_patch(&doc, &comparison.source_to_diagram_proposal.topology_patch)
        {
            if !deps
                .queries
                .validate_document(&document, Default::default())
                .has_errors()
            {
                let fp = fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
                let persist_deps = ProposalPersistenceDeps {
                    proposals: deps.proposals,
                    nonce_source: deps.nonce_source,
                    actor: deps.actor,
                };
                let (pid, exp) = persist_typed_proposal_record(
                    &persist_deps,
                    TypedProposalRecordInput {
                        subtype: ProposalSubtype::TopologyPatch,
                        is_pre_document_draft: false,
                        base_doc_id: &doc_id,
                        base_rev: doc.document_revision,
                        base_fp: &fp,
                        candidate: *document,
                        diff_val: json!({
                            "drift_items": comparison.drift.items.len(),
                            "in_sync_count": comparison.drift.in_sync_count,
                            "stale_candidates": comparison.source_to_diagram_proposal.stale_candidates_preserved
                        }),
                        summary: "Source comparison IaC -> Diagram proposal",
                        now,
                    },
                )?;
                proposal_id = Some(pid);
                expires_at = exp;
                status = "pending_approval";
            }
        }
    }
    let handoff = proposal_id
        .as_deref()
        .map(|pid| deps.policy_guard.build_review_handoff(Some(&doc_id), pid));
    Ok(json!({
        "status": status,
        "document_id": doc_id,
        "requires_approval": true,
        "proposal_id": proposal_id,
        "proposal_subtype": proposal_id.as_ref().map(|_| "topology_patch"),
        "state_revision": proposal_id.as_ref().map(|_| 0u64),
        "expires_at_epoch_secs": expires_at,
        "comparison": comparison,
        "review_handoff": handoff
    }))
}

pub(crate) fn get_drift_report(
    queries: &DocumentQueries<'_>,
    governance_drift: &GovernanceDriftFacade<'_>,
    args: GetDriftReportArgs,
) -> Result<Value, ToolExecError> {
    let (doc_id, comparison) = compare_document_with_iac(CompareWithIacInput {
        queries,
        governance_drift,
        document_id: &args.document_id,
        source_kind: args.source_kind.as_str(),
        source_id: args.source_id,
        content: &args.content,
        guardrail_policy: args.policy.map(|p| p.as_str()),
    })?;
    Ok(json!({
        "document_id": doc_id,
        "drift": comparison.drift
    }))
}

pub(crate) fn preview_finding_autofix(
    deps: GovernanceProposalDeps<'_>,
    args: PreviewFindingAutofixArgs,
    cancel: &dyn CancellationCheck,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    let policy = deps.policy_guard.effective_policy();
    let now = unix_now_secs();
    let preview = deps
        .governance_drift
        .preview_finding_autofix_with_live_catalog(
            &doc,
            &args.finding_id,
            policy.governance_monthly_budget_usd,
            args.monthly_budget_usd,
            now,
            cancel,
        )
        .map_err(ToolExecError::from_app_err)?;
    let (proposal_id, expires_at, status) = if !preview.after_layout.validation.has_errors() {
        let persist_deps = ProposalPersistenceDeps {
            proposals: deps.proposals,
            nonce_source: deps.nonce_source,
            actor: deps.actor,
        };
        let summary = format!("Auto-fix for finding {}", preview.auto_fix.finding_id);
        let (pid, exp) = persist_typed_proposal_record(
            &persist_deps,
            TypedProposalRecordInput {
                subtype: ProposalSubtype::Autofix,
                is_pre_document_draft: false,
                base_doc_id: &doc.meta.id,
                base_rev: doc.document_revision,
                base_fp: &preview.edit_gate_fingerprint,
                candidate: preview.proposed_document.clone(),
                diff_val: json!({
                    "finding_id": preview.auto_fix.finding_id,
                    "rule_id": preview.auto_fix.rule_id,
                    "cost_delta": preview.guardrail_preview.cost_delta
                }),
                summary: &summary,
                now,
            },
        )?;
        (Some(pid), exp, "pending_approval")
    } else {
        (None, None, "validation_failed")
    };

    deps.policy_guard.audit(
        deps.actor,
        Some(&doc.meta.id),
        "eca_preview_finding_autofix",
        status,
        json!({
            "proposal_id": proposal_id,
            "finding_id": preview.auto_fix.finding_id,
            "rule_id": preview.auto_fix.rule_id,
            "edit_gate_fingerprint": preview.edit_gate_fingerprint
        }),
        now,
    )?;

    let after_layout_summary: Vec<Value> = preview
        .after_layout
        .layouts
        .iter()
        .map(|l| {
            json!({
                "page_id": l.page_id,
                "bounds": l.bounds,
                "stats": l.stats,
                "quality": l.quality
            })
        })
        .collect();
    let full_pages: Vec<Value> = preview
        .proposed_document
        .pages
        .iter()
        .map(|p| json!({ "id": p.id, "name": p.name, "topology": p.topology }))
        .collect();
    let page_summaries: Vec<Value> = preview
        .proposed_document
        .pages
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "container_count": p.topology.containers.len(),
                "node_count": p.topology.nodes.len(),
                "edge_count": p.topology.edges.len(),
                "truncated": true
            })
        })
        .collect();

    let handoff = proposal_id.as_deref().map(|pid| {
        deps.policy_guard
            .build_review_handoff(Some(&doc.meta.id), pid)
    });
    let budget_eval = &preview.guardrail_preview.budget_evaluation;
    let mut payload = json!({
        "status": status,
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "requires_approval": true,
        "committed": preview.committed,
        "proposal_id": proposal_id,
        "proposal_subtype": proposal_id.as_ref().map(|_| "autofix"),
        "state_revision": proposal_id.as_ref().map(|_| 0u64),
        "expires_at_epoch_secs": expires_at,
        "auto_fix": preview.auto_fix,
        "proposed_pages": full_pages,
        "proposed_pages_truncated": false,
        "guardrail_preview": preview.guardrail_preview,
        "effective_monthly_budget_usd": budget_eval.effective_monthly_budget_usd,
        "estimate_status": budget_eval.estimate_status,
        "budget_evaluation": budget_eval,
        "monthly_budget_estimate_enforced": budget_eval.monthly_budget_estimate_enforced,
        "monthly_budget_enforced": budget_eval.monthly_budget_enforced,
        "after_layout_summary": after_layout_summary,
        "edit_gate_fingerprint": preview.edit_gate_fingerprint,
        "review_handoff": handoff
    });

    if measure_tool_frame_bytes(&payload) > TARGET_PREVIEW_BYTES {
        payload["proposed_pages"] = Value::Array(page_summaries);
        payload["proposed_pages_truncated"] = json!(true);
        payload["inspect_hint"] =
            json!("Proposed topology exceeds frame target; inspect sections via p2a_get_proposal.");
    }
    if measure_tool_frame_bytes(&payload) > TARGET_PREVIEW_BYTES {
        let findings_total = preview.guardrail_preview.proposed_review.findings.len();
        let findings_preview: Vec<Value> = preview
            .guardrail_preview
            .proposed_review
            .findings
            .iter()
            .take(5)
            .map(|f| json!(f))
            .collect();
        payload["guardrail_preview"] = json!({
            "committed": preview.guardrail_preview.committed,
            "truncated": true,
            "budget_evaluation": preview.guardrail_preview.budget_evaluation,
            "proposed_review": {
                "guardrail_passed": preview.guardrail_preview.proposed_review.guardrail_passed,
                "summary": preview.guardrail_preview.proposed_review.summary,
                "findings_total": findings_total,
                "findings": findings_preview
            },
            "cost_delta": {
                "before_total_monthly_usd_est": preview.guardrail_preview.cost_delta.before_estimate.total_monthly_usd_est,
                "proposed_total_monthly_usd_est": preview.guardrail_preview.cost_delta.proposed_estimate.total_monthly_usd_est,
                "delta_monthly_usd": preview.guardrail_preview.cost_delta.delta_monthly_usd,
                "percentage_delta": preview.guardrail_preview.cost_delta.percentage_delta,
                "line_items_truncated": true
            }
        });
    }
    if measure_tool_frame_bytes(&payload) > TARGET_PREVIEW_BYTES {
        payload["auto_fix"] = json!({
            "finding_id": preview.auto_fix.finding_id,
            "rule_id": preview.auto_fix.rule_id,
            "patch_operation_count": preview.auto_fix.patch.operations.len(),
            "patch_summary": preview.auto_fix.patch.summary,
            "truncated": true
        });
        payload["guardrail_preview"]["proposed_review"]["findings"] = json!([]);
    }

    Ok(payload)
}

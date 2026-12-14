//! Candidate proposal target resolution, drift comparison, and 1-click Auto-Fix preview handlers.

use p2a_application::ProposalSubtype;
use p2a_ports::CancellationCheck;
use p2a_schema::{
    apply_topology_patch, fingerprint_topology, ArchitectureDocument, PatchApplyOutcome,
};
use serde_json::{json, Value};

use crate::protocol::budget::{measure_tool_frame_bytes, TARGET_PREVIEW_BYTES};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{CompareSourcesArgs, GetDriftReportArgs, PreviewFindingAutofixArgs};

impl McpExecutionContext {
    pub(crate) fn resolve_document_or_proposal_target(
        &self,
        raw_doc_id: Option<&str>,
        raw_prop_id: Option<&str>,
    ) -> Result<(ArchitectureDocument, &'static str, Option<String>), ToolExecError> {
        let doc_id = normalize_target_id(raw_doc_id, "document_id")?;
        let prop_id = normalize_target_id(raw_prop_id, "proposal_id")?;
        match (doc_id, prop_id) {
            (Some(did), None) => {
                let doc = self.open_document_or_not_found(did)?;
                Ok((doc, "live_document", None))
            }
            (None, Some(pid)) => {
                let now = unix_now_secs();
                let bundle = self
                    .shared
                    .services
                    .runtime_runs
                    .preview_mcp_proposal_workspace(None, pid, now)
                    .map_err(ToolExecError::from_app_err)?;
                match bundle.status.as_str() {
                    "expired" => {
                        return Err(ToolExecError::policy_denied(
                            "PROPOSAL_EXPIRED",
                            format!("proposal '{pid}' has expired"),
                        ));
                    }
                    "pending_approval" | "approved_by_human" => {}
                    other => {
                        return Err(ToolExecError::conflict(
                            "PROPOSAL_ALREADY_DECIDED",
                            format!("proposal '{pid}' cannot be inspected (status='{other}')"),
                        ));
                    }
                }
                if !bundle.is_pre_document_draft {
                    let live_doc = self.open_document_or_not_found(&bundle.document_id)?;
                    let live_fp = fingerprint_topology(&live_doc)
                        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
                    if live_doc.document_revision != bundle.base_revision
                        || live_fp != bundle.fingerprint
                    {
                        return Err(ToolExecError::conflict(
                            "PROPOSAL_STALE",
                            format!(
                                "proposal '{pid}' is stale against live document '{}' (base_revision={}, live_revision={})",
                                bundle.document_id, bundle.base_revision, live_doc.document_revision
                            ),
                        )
                        .with_recovery(
                            "The live document changed after this proposal was created. Inspect live topology or generate a fresh proposal.",
                            Some("p2a_get_topology"),
                            Some(json!({
                                "document_id": bundle.document_id,
                                "proposal_id": pid,
                                "base_revision": bundle.base_revision,
                                "live_revision": live_doc.document_revision,
                                "live_topology_fingerprint": live_fp,
                            })),
                        ));
                    }
                }
                let doc = bundle.proposed_document.ok_or_else(|| {
                    ToolExecError::invalid_input(
                        "PROPOSAL_HAS_NO_DIAGRAM",
                        format!(
                            "proposal '{pid}' (kind '{}') has no diagram topology",
                            bundle.kind
                        ),
                    )
                })?;
                Ok((doc, "proposal", Some(pid.to_string())))
            }
            _ => Err(ToolExecError::invalid_input(
                "INVALID_TARGET",
                "provide exactly one of 'document_id' or 'proposal_id' (mutually exclusive)",
            )),
        }
    }

    pub(crate) fn tool_compare_sources(
        &self,
        args: CompareSourcesArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let (doc_id, comparison) = self.compare_document_with_iac(
            &args.document_id,
            args.source_kind.as_str(),
            args.source_id,
            &args.content,
            args.policy.map(|p| p.as_str()),
        )?;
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
                if !self
                    .shared
                    .services
                    .validator
                    .validate_document_default(&document)
                    .has_errors()
                {
                    let fp =
                        fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
                    let (pid, exp) = self.persist_typed_proposal_record(
                        ProposalSubtype::TopologyPatch,
                        false,
                        &doc_id,
                        doc.document_revision,
                        &fp,
                        *document,
                        json!({
                            "drift_items": comparison.drift.items.len(),
                            "in_sync_count": comparison.drift.in_sync_count,
                            "stale_candidates": comparison.source_to_diagram_proposal.stale_candidates_preserved
                        }),
                        "Source comparison IaC -> Diagram proposal",
                        now,
                    )?;
                    proposal_id = Some(pid);
                    expires_at = exp;
                    status = "pending_approval";
                }
            }
        }
        let handoff = proposal_id
            .as_deref()
            .map(|pid| self.build_review_handoff(Some(&doc_id), pid));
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

    pub(crate) fn tool_get_drift_report(
        &self,
        args: GetDriftReportArgs,
    ) -> Result<Value, ToolExecError> {
        let (doc_id, comparison) = self.compare_document_with_iac(
            &args.document_id,
            args.source_kind.as_str(),
            args.source_id,
            &args.content,
            args.policy.map(|p| p.as_str()),
        )?;
        Ok(json!({
            "document_id": doc_id,
            "drift": comparison.drift
        }))
    }

    pub(crate) fn tool_preview_finding_autofix(
        &self,
        args: PreviewFindingAutofixArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let policy = self.effective_policy();
        let snap = self.shared.services.catalog.snapshot();
        let now = unix_now_secs();
        let preview = self
            .shared
            .services
            .governance
            .preview_finding_autofix_with_budget_policy(
                &doc,
                &snap,
                &args.finding_id,
                policy.governance_monthly_budget_usd,
                args.monthly_budget_usd,
                now,
                cancel,
            )
            .map_err(ToolExecError::from_app_err)?;
        let (proposal_id, expires_at, status) = if !preview.after_layout.validation.has_errors() {
            let (pid, exp) = self.persist_typed_proposal_record(
                ProposalSubtype::Autofix,
                false,
                &doc.meta.id,
                doc.document_revision,
                &preview.edit_gate_fingerprint,
                preview.proposed_document.clone(),
                json!({
                    "finding_id": preview.auto_fix.finding_id,
                    "rule_id": preview.auto_fix.rule_id,
                    "cost_delta": preview.guardrail_preview.cost_delta
                }),
                &format!("Auto-fix for finding {}", preview.auto_fix.finding_id),
                now,
            )?;
            (Some(pid), exp, "pending_approval")
        } else {
            (None, None, "validation_failed")
        };

        self.audit(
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

        let handoff = proposal_id
            .as_deref()
            .map(|pid| self.build_review_handoff(Some(&doc.meta.id), pid));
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
            payload["inspect_hint"] = json!(
                "Proposed topology exceeds frame target; inspect sections via p2a_get_proposal."
            );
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
}

fn normalize_target_id<'a>(
    raw: Option<&'a str>,
    field: &str,
) -> Result<Option<&'a str>, ToolExecError> {
    match raw {
        None => Ok(None),
        Some(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Err(ToolExecError::invalid_input(
                    "INVALID_TARGET",
                    format!("'{field}' must not be blank when supplied"),
                ))
            } else {
                Ok(Some(trimmed))
            }
        }
    }
}

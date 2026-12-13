//! Validation, Well-Architected review, Security/Cost guardrails, and IaC drift/sync analysis MCP tools.

use p2a_application::{
    enforce_governance_fail_on, parse_guardrail_policy, GovernanceFailOn, ProposalSubtype,
    RenderArchitectureRequest, SourceComparisonBundle, MONTHLY_BUDGET_ADVISORY_MODE,
    MONTHLY_BUDGET_ENFORCED,
};
use p2a_ports::CancellationCheck;
use p2a_schema::{apply_topology_patch, fingerprint_topology, PatchApplyOutcome};
use serde_json::{json, Value};

use crate::protocol::budget::{measure_tool_frame_bytes, TARGET_PREVIEW_BYTES};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::waivers::evaluate_policy_guardrails;
use crate::protocol::McpExecutionContext;
use crate::tools::{
    CompareSourcesArgs, EvaluateGuardrailsArgs, GetDriftReportArgs, PreviewFindingAutofixArgs,
    ReviewArchitectureArgs, ValidateArchitectureArgs,
};

impl McpExecutionContext {
    pub(crate) fn tool_validate_architecture(
        &self,
        args: ValidateArchitectureArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let mut vopts = RenderArchitectureRequest::default().validator_options;
        vopts.strict_aws = args.strict_aws;
        let report = self
            .shared
            .services
            .validator
            .validate_document(&doc, vopts);
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "has_errors": report.has_errors(),
            "issues": report.issues
        }))
    }

    pub(crate) fn tool_review_architecture(
        &self,
        args: ReviewArchitectureArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let policy = self.effective_policy();
        let waivers =
            self.resolve_trusted_waivers(doc.document_revision, args.waiver_ids.as_deref())?;
        let now = unix_now_secs();
        let bundle = self
            .shared
            .services
            .governance
            .review_document(
                &doc,
                args.monthly_budget_usd,
                waivers,
                now,
                false,
                args.include_not_applicable,
            )
            .map_err(ToolExecError::from_app_err)?;
        let policy_threshold = enforce_governance_fail_on(None, policy.governance_fail_on)
            .map_err(ToolExecError::from_app_err)?;
        let policy_guardrail_passed = evaluate_policy_guardrails(
            &bundle.review.findings,
            bundle.review.summary.expired_waivers_count,
            policy_threshold,
            policy.fail_on_expired_waivers,
        );
        self.audit(
            Some(&doc.meta.id),
            "eca_review_architecture",
            "completed",
            json!({
                "findings": bundle.review.findings.len(),
                "waived_count": bundle.review.summary.waived_count,
                "expired_waivers_count": bundle.review.summary.expired_waivers_count,
                "ruleset_hash": bundle.review.ruleset_hash
            }),
            now,
        )?;
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "bundle": bundle,
            "policy_guardrail_passed": policy_guardrail_passed,
            "governance_fail_on": policy_threshold.as_str(),
            "monthly_budget_advisory_mode": MONTHLY_BUDGET_ADVISORY_MODE,
            "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED
        }))
    }

    pub(crate) fn tool_evaluate_guardrails(
        &self,
        args: EvaluateGuardrailsArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let policy = self.effective_policy();
        if args.strict == Some(false)
            && policy
                .governance_fail_on
                .is_some_and(|g| g >= GovernanceFailOn::High)
        {
            return Err(ToolExecError::policy_denied(
                "POLICY_FAIL_ON_DOWNGRADE",
                format!(
                    "strict=false cannot downgrade workspace policy governance.fail_on '{}'",
                    policy
                        .governance_fail_on
                        .map(GovernanceFailOn::as_str)
                        .unwrap_or("high")
                ),
            ));
        }
        let waivers =
            self.resolve_trusted_waivers(doc.document_revision, args.waiver_ids.as_deref())?;
        let now = unix_now_secs();
        let strict = args.strict.unwrap_or(true)
            || policy
                .governance_fail_on
                .is_some_and(|g| g >= GovernanceFailOn::High);
        let bundle = self
            .shared
            .services
            .governance
            .review_document(&doc, args.monthly_budget_usd, waivers, now, strict, false)
            .map_err(ToolExecError::from_app_err)?;
        let policy_threshold = enforce_governance_fail_on(None, policy.governance_fail_on)
            .map_err(ToolExecError::from_app_err)?;
        let policy_ok = evaluate_policy_guardrails(
            &bundle.review.findings,
            bundle.review.summary.expired_waivers_count,
            policy_threshold,
            policy.fail_on_expired_waivers,
        );
        let guardrail_passed = bundle.review.guardrail_passed && policy_ok;
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "strict": strict,
            "guardrail_passed": guardrail_passed,
            "summary": bundle.review.summary,
            "findings": bundle.review.findings,
            "estimated_monthly_usd": bundle.pricing.total_monthly_usd_est,
            "monthly_budget_advisory_only": MONTHLY_BUDGET_ADVISORY_MODE == "advisory_only",
            "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED
        }))
    }

    pub(crate) fn compare_document_with_iac(
        &self,
        document_id: &str,
        source_kind: &str,
        source_id: Option<String>,
        content: &str,
        policy: Option<&str>,
    ) -> Result<(String, SourceComparisonBundle), ToolExecError> {
        let doc = self.open_document_or_not_found(document_id)?;
        let resolved_source_id = source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-source".to_string());
        let now = unix_now_secs();
        let comparison = self
            .shared
            .services
            .governance
            .compare_diagram_against_iac(
                &doc,
                source_kind,
                &resolved_source_id,
                content,
                parse_guardrail_policy(policy),
                &format!("epoch:{now}"),
            )
            .map_err(ToolExecError::from_app_err)?;
        Ok((doc.meta.id, comparison))
    }

    pub(crate) fn tool_compare_sources(
        &self,
        args: CompareSourcesArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let (doc_id, comparison) = self.compare_document_with_iac(
            &args.document_id,
            &args.source_kind,
            args.source_id,
            &args.content,
            args.policy.as_deref(),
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
            &args.source_kind,
            args.source_id,
            &args.content,
            args.policy.as_deref(),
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
        let snap = self.shared.services.catalog.snapshot();
        let now = unix_now_secs();
        let preview = self
            .shared
            .services
            .governance
            .preview_finding_autofix(
                &doc,
                &snap,
                &args.finding_id,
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

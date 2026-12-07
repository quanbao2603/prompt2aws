//! Validation, Well-Architected review, Security/Cost guardrails, and IaC drift/sync analysis MCP tools.

use p2a_application::{parse_guardrail_policy, RenderArchitectureRequest, SourceComparisonBundle};
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpSession;
use crate::tools::{
    CompareSourcesArgs, EvaluateGuardrailsArgs, GetDriftReportArgs, PreviewFindingAutofixArgs,
    ProposeDiagramToIacArgs, ProposeIacToDiagramArgs, ReviewArchitectureArgs,
    ValidateArchitectureArgs,
};

impl McpSession {
    pub(crate) fn tool_validate_architecture(
        &self,
        args: ValidateArchitectureArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let mut vopts = RenderArchitectureRequest::default().validator_options;
        vopts.strict_aws = args.strict_aws;
        let report = self.services.validator.validate_document(&doc, vopts);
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
        let now = unix_now_secs();
        let bundle = self
            .services
            .governance
            .review_document(
                &doc,
                args.monthly_budget_usd,
                Vec::new(),
                now,
                false,
                args.include_not_applicable,
            )
            .map_err(ToolExecError::from_app_err)?;
        self.audit(
            Some(&doc.meta.id),
            "eca_review_architecture",
            "completed",
            json!({
                "findings": bundle.review.findings.len(),
                "ruleset_hash": bundle.review.ruleset_hash
            }),
            now,
        )?;
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "bundle": bundle
        }))
    }

    pub(crate) fn tool_evaluate_guardrails(
        &self,
        args: EvaluateGuardrailsArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let now = unix_now_secs();
        let strict = args.strict.unwrap_or(true);
        let bundle = self
            .services
            .governance
            .review_document(
                &doc,
                args.monthly_budget_usd,
                Vec::new(),
                now,
                strict,
                false,
            )
            .map_err(ToolExecError::from_app_err)?;
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "strict": strict,
            "guardrail_passed": bundle.review.guardrail_passed,
            "summary": bundle.review.summary,
            "findings": bundle.review.findings,
            "estimated_monthly_usd": bundle.pricing.total_monthly_usd_est
        }))
    }

    fn compare_document_with_iac(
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
        let (doc_id, comparison) = self.compare_document_with_iac(
            &args.document_id,
            &args.source_kind,
            args.source_id,
            &args.content,
            args.policy.as_deref(),
        )?;
        Ok(json!({
            "document_id": doc_id,
            "requires_approval": true,
            "comparison": comparison
        }))
    }

    pub(crate) fn tool_propose_diagram_to_iac(
        &self,
        args: ProposeDiagramToIacArgs,
    ) -> Result<Value, ToolExecError> {
        let (doc_id, comparison) = self.compare_document_with_iac(
            &args.document_id,
            &args.source_kind,
            args.source_id,
            &args.content,
            None,
        )?;
        Ok(json!({
            "document_id": doc_id,
            "requires_approval": true,
            "proposal": comparison.diagram_to_iac_proposal
        }))
    }

    pub(crate) fn tool_propose_iac_to_diagram(
        &self,
        args: ProposeIacToDiagramArgs,
    ) -> Result<Value, ToolExecError> {
        let (doc_id, comparison) = self.compare_document_with_iac(
            &args.document_id,
            &args.source_kind,
            args.source_id,
            &args.content,
            None,
        )?;
        Ok(json!({
            "document_id": doc_id,
            "requires_approval": true,
            "proposal": comparison.source_to_diagram_proposal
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
        let snap = self.services.catalog.snapshot();
        let now = unix_now_secs();
        let preview = self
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
        self.audit(
            Some(&doc.meta.id),
            "eca_preview_finding_autofix",
            "preview_ready",
            json!({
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
        let proposed_pages: Vec<Value> = preview
            .proposed_document
            .pages
            .iter()
            .map(|p| json!({ "id": p.id, "name": p.name, "topology": p.topology }))
            .collect();

        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "requires_approval": true,
            "committed": preview.committed,
            "auto_fix": preview.auto_fix,
            "proposed_pages": proposed_pages,
            "guardrail_preview": preview.guardrail_preview,
            "after_layout_summary": after_layout_summary,
            "edit_gate_fingerprint": preview.edit_gate_fingerprint
        }))
    }
}

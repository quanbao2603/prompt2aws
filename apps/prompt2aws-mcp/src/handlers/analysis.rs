//! Validation, Well-Architected review, Security/Cost guardrails, and IaC comparison MCP helpers.

use p2a_application::{
    enforce_governance_fail_on, parse_guardrail_policy, GovernanceFailOn,
    RenderArchitectureRequest, SourceComparisonBundle,
};
use serde_json::{json, Value};

use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::waivers::evaluate_policy_guardrails;
use crate::protocol::McpExecutionContext;
use crate::tools::{EvaluateGuardrailsArgs, ReviewArchitectureArgs, ValidateArchitectureArgs};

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
        let (doc, source_kind, proposal_id) = self.resolve_document_or_proposal_target(
            args.document_id.as_deref(),
            args.proposal_id.as_deref(),
        )?;
        let policy = self.effective_policy();
        let waivers =
            self.resolve_trusted_waivers(doc.document_revision, args.waiver_ids.as_deref())?;
        let now = unix_now_secs();
        let bundle = self
            .shared
            .services
            .governance
            .review_document_with_budget_policy(
                &doc,
                policy.governance_monthly_budget_usd,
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
        let budget_eval = &bundle.budget_evaluation;
        Ok(json!({
            "document_id": doc.meta.id,
            "source_kind": source_kind,
            "proposal_id": proposal_id,
            "document_revision": doc.document_revision,
            "policy_guardrail_passed": policy_guardrail_passed,
            "governance_fail_on": policy_threshold.as_str(),
            "effective_monthly_budget_usd": budget_eval.effective_monthly_budget_usd,
            "estimate_status": budget_eval.estimate_status,
            "budget_evaluation": budget_eval,
            "monthly_budget_estimate_enforced": budget_eval.monthly_budget_estimate_enforced,
            "monthly_budget_advisory_mode": budget_eval.monthly_budget_advisory_mode,
            "monthly_budget_enforced": budget_eval.monthly_budget_enforced,
            "bundle": bundle
        }))
    }

    pub(crate) fn tool_evaluate_guardrails(
        &self,
        args: EvaluateGuardrailsArgs,
    ) -> Result<Value, ToolExecError> {
        let (doc, source_kind, proposal_id) = self.resolve_document_or_proposal_target(
            args.document_id.as_deref(),
            args.proposal_id.as_deref(),
        )?;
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
            .review_document_with_budget_policy(
                &doc,
                policy.governance_monthly_budget_usd,
                args.monthly_budget_usd,
                waivers,
                now,
                strict,
                false,
            )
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
        let budget_eval = &bundle.budget_evaluation;
        Ok(json!({
            "document_id": doc.meta.id,
            "source_kind": source_kind,
            "proposal_id": proposal_id,
            "document_revision": doc.document_revision,
            "strict": strict,
            "guardrail_passed": guardrail_passed,
            "summary": bundle.review.summary,
            "findings": bundle.review.findings,
            "estimated_monthly_usd": bundle.pricing.total_monthly_usd_est,
            "effective_monthly_budget_usd": budget_eval.effective_monthly_budget_usd,
            "estimate_status": budget_eval.estimate_status,
            "budget_evaluation": budget_eval,
            "monthly_budget_estimate_enforced": budget_eval.monthly_budget_estimate_enforced,
            "monthly_budget_advisory_only": budget_eval.monthly_budget_advisory_mode == "advisory_only",
            "monthly_budget_enforced": budget_eval.monthly_budget_enforced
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
}

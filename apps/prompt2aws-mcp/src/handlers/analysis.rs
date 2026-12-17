//! Validation, Well-Architected review, Security/Cost guardrails, and IaC comparison MCP helpers.

use p2a_application::{
    enforce_governance_fail_on, parse_guardrail_policy, DocumentQueries, GovernanceDriftFacade,
    GovernanceFailOn, ProposalWorkflowFacade, RenderArchitectureRequest, ReviewDocumentRequest,
    SourceComparisonBundle,
};
use p2a_ports::{
    is_valid_aws_profile_name, CancellationCheck, LiveGovernanceScanRequest, LiveGovernanceSource,
};
use serde_json::{json, Value};

use crate::handlers::analysis_proposal::resolve_document_or_proposal_target;
use crate::handlers::documents::open_document_or_not_found;
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::waivers::evaluate_policy_guardrails;
use crate::tools::{
    EvaluateGuardrailsArgs, ReviewArchitectureArgs, ReviewAwsLiveArgs, ValidateArchitectureArgs,
};

/// Narrow dependencies for Well-Architected review and guardrail evaluation (`S4-2`).
pub(crate) struct ArchitectureReviewDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub proposals: ProposalWorkflowFacade<'a>,
    pub governance_drift: GovernanceDriftFacade<'a>,
    pub policy_guard: &'a McpPolicyGuard,
    pub cancel: &'a dyn CancellationCheck,
}

/// Narrow input for diagram-vs-IaC comparison (`S4-2`).
pub(crate) struct CompareWithIacInput<'a> {
    pub queries: &'a DocumentQueries<'a>,
    pub governance_drift: &'a GovernanceDriftFacade<'a>,
    pub document_id: &'a str,
    pub source_kind: &'a str,
    pub source_id: Option<String>,
    pub content: &'a str,
    pub guardrail_policy: Option<&'a str>,
}

pub(crate) fn validate_architecture(
    queries: &DocumentQueries<'_>,
    args: ValidateArchitectureArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let mut vopts = RenderArchitectureRequest::default().validator_options;
    vopts.strict_aws = args.strict_aws;
    let report = queries.validate_document(&doc, vopts);
    Ok(json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "has_errors": report.has_errors(),
        "issues": report.issues
    }))
}

pub(crate) fn review_architecture(
    deps: ArchitectureReviewDeps<'_>,
    args: ReviewArchitectureArgs,
) -> Result<Value, ToolExecError> {
    let (doc, source_kind, proposal_id) = resolve_document_or_proposal_target(
        &deps.queries,
        &deps.proposals,
        args.document_id.as_deref(),
        args.proposal_id.as_deref(),
    )?;
    let policy = deps.policy_guard.effective_policy();
    let waivers = deps
        .policy_guard
        .resolve_trusted_waivers(doc.document_revision, args.waiver_ids.as_deref())?;
    let now = unix_now_secs();
    let bundle = deps
        .governance_drift
        .review_document_with_budget_policy(ReviewDocumentRequest {
            doc: &doc,
            policy_budget_usd: policy.governance_monthly_budget_usd,
            request_budget_usd: args.monthly_budget_usd,
            waivers,
            now_epoch_secs: now,
            strict_guardrails: false,
            include_not_applicable: args.include_not_applicable,
        })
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

pub(crate) async fn review_aws_live(
    deps: ArchitectureReviewDeps<'_>,
    args: ReviewAwsLiveArgs,
) -> Result<Value, ToolExecError> {
    let region = args.region.trim();
    if region.is_empty()
        || region.len() > 64
        || !region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(ToolExecError::invalid_input(
            "INVALID_REGION",
            "invalid AWS region identifier",
        ));
    }
    if args
        .profile
        .as_deref()
        .is_some_and(|profile| !is_valid_aws_profile_name(profile))
    {
        return Err(ToolExecError::invalid_input(
            "INVALID_PROFILE",
            "invalid AWS profile name",
        ));
    }
    let max_findings = args.max_findings.unwrap_or(500);
    if !(1..=1000).contains(&max_findings) {
        return Err(ToolExecError::invalid_input(
            "INVALID_MAX_FINDINGS",
            "max_findings must be between 1 and 1000",
        ));
    }
    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    let policy = deps.policy_guard.effective_policy();
    let waivers = deps
        .policy_guard
        .resolve_trusted_waivers(doc.document_revision, args.waiver_ids.as_deref())?;
    let sources = args
        .sources
        .unwrap_or_default()
        .into_iter()
        .map(|source| match source.trim().to_ascii_lowercase().as_str() {
            "securityhub" | "security-hub" => Ok(LiveGovernanceSource::SecurityHub),
            "config" | "aws-config" => Ok(LiveGovernanceSource::AwsConfig),
            "wa_tool" | "wellarchitected" | "well-architected" => {
                Ok(LiveGovernanceSource::WellArchitectedTool)
            }
            other => Err(ToolExecError::invalid_input(
                "INVALID_LIVE_SOURCE",
                format!("unknown live AWS source '{other}'"),
            )),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let bundle = deps
        .governance_drift
        .review_document_with_live_governance(
            ReviewDocumentRequest {
                doc: &doc,
                policy_budget_usd: policy.governance_monthly_budget_usd,
                request_budget_usd: args.monthly_budget_usd,
                waivers,
                now_epoch_secs: unix_now_secs(),
                strict_guardrails: false,
                include_not_applicable: args.include_not_applicable,
            },
            LiveGovernanceScanRequest {
                region: region.to_string(),
                profile: args.profile,
                sources,
                wa_workload_id: args.wa_workload_id,
                wa_lens: args.wa_lens,
                max_findings,
            },
            deps.cancel,
        )
        .await
        .map_err(ToolExecError::from_app_err)?;
    Ok(json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "region": region,
        "bundle": bundle,
    }))
}

pub(crate) fn evaluate_guardrails(
    deps: ArchitectureReviewDeps<'_>,
    args: EvaluateGuardrailsArgs,
) -> Result<Value, ToolExecError> {
    let (doc, source_kind, proposal_id) = resolve_document_or_proposal_target(
        &deps.queries,
        &deps.proposals,
        args.document_id.as_deref(),
        args.proposal_id.as_deref(),
    )?;
    let policy = deps.policy_guard.effective_policy();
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
    let waivers = deps
        .policy_guard
        .resolve_trusted_waivers(doc.document_revision, args.waiver_ids.as_deref())?;
    let now = unix_now_secs();
    let strict = args.strict.unwrap_or(true)
        || policy
            .governance_fail_on
            .is_some_and(|g| g >= GovernanceFailOn::High);
    let bundle = deps
        .governance_drift
        .review_document_with_budget_policy(ReviewDocumentRequest {
            doc: &doc,
            policy_budget_usd: policy.governance_monthly_budget_usd,
            request_budget_usd: args.monthly_budget_usd,
            waivers,
            now_epoch_secs: now,
            strict_guardrails: strict,
            include_not_applicable: false,
        })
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
    input: CompareWithIacInput<'_>,
) -> Result<(String, SourceComparisonBundle), ToolExecError> {
    let doc = open_document_or_not_found(input.queries, input.document_id)?;
    let resolved_source_id = input
        .source_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "mcp-source".to_string());
    let now = unix_now_secs();
    let comparison = input
        .governance_drift
        .compare_diagram_against_iac(
            &doc,
            input.source_kind,
            &resolved_source_id,
            input.content,
            parse_guardrail_policy(input.guardrail_policy),
            &format!("epoch:{now}"),
        )
        .map_err(ToolExecError::from_app_err)?;
    Ok((doc.meta.id, comparison))
}

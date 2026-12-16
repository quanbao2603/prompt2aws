//! Bedrock token-budget Cost Optimization rule (`COST-BEDROCK-TOKEN-BUDGET-001`).

use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    doc_policy_u64, is_bedrock_node, meta_bool, meta_u64, rule_def, SingleElementFinding,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct BedrockTokenBudgetRule;

impl WellArchitectedRule for BedrockTokenBudgetRule {
    fn id(&self) -> &'static str {
        "COST-BEDROCK-TOKEN-BUDGET-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Amazon Bedrock workloads should configure token budget or throughput cost controls",
            "Bedrock inference workloads should define max_tokens_budget > 0, profile budget_limit > 0, or provisioned_throughput_budget_checked = true.",
            false,
        )
    }

    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_bedrock_node(n, ctx.catalog))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        let profile_budget = ctx
            .canonical
            .profiles
            .iac
            .as_ref()
            .and_then(|i| i.variables.get("budget_limit"))
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
            })
            .or_else(|| {
                doc_policy_u64(
                    ctx.canonical,
                    &["budget_limit", "max_tokens_budget", "bedrock_token_budget"],
                )
            });

        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_bedrock_node(n, ctx.catalog))
        {
            let max_tokens = meta_u64(
                &n.metadata,
                &["max_tokens_budget", "token_budget", "monthly_token_budget"],
            );
            let node_budget = meta_u64(&n.metadata, &["budget_limit"]);
            let pricing_budget = n
                .pricing
                .as_ref()
                .and_then(|p| meta_u64(&p.usage_profile, &["budget_limit", "max_tokens_budget"]));
            let pt_checked = meta_bool(&n.metadata, &["provisioned_throughput_budget_checked"]);
            let budget_enabled = meta_bool(&n.metadata, &["token_budget_enabled"]);

            if budget_enabled == Some(false)
                || max_tokens == Some(0)
                || node_budget == Some(0)
                || pt_checked == Some(false)
            {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!(
                            "Bedrock workload '{}' disables or zeroes token budget guardrails",
                            n.label
                        ),
                        rationale: "Unbounded GenAI token consumption or unreviewed Provisioned Throughput creates runaway inference spend.",
                        field: "metadata.max_tokens_budget",
                        observed: format!(
                            "max_tokens_budget={max_tokens:?}, provisioned_throughput_budget_checked={pt_checked:?}"
                        ),
                        expected: "max_tokens_budget > 0 or provisioned_throughput_budget_checked = true",
                        remediation_step: "Define max_tokens_budget > 0 (or AWS Budget / Provisioned Throughput review) for the Bedrock workload.",
                        iac_hint: Some("aws_budgets_budget or max_tokens_budget guardrail"),
                    }
                    .build(ctx.topology_fingerprint),
                );
                continue;
            }

            if max_tokens.is_some_and(|v| v > 0)
                || node_budget.is_some_and(|v| v > 0)
                || pricing_budget.is_some_and(|v| v > 0)
                || profile_budget.is_some_and(|v| v > 0)
                || pt_checked == Some(true)
            {
                continue;
            }

            out.push(
                SingleElementFinding {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity: FindingSeverity::Unknown,
                    status: FindingStatus::Unknown,
                    confidence: Confidence::Low,
                    element_id: &n.id,
                    title: format!("Bedrock workload '{}' token budget posture is unknown", n.label),
                    rationale: "No max_tokens_budget, budget_limit, or provisioned_throughput_budget_checked metadata was provided.",
                    field: "metadata.max_tokens_budget",
                    observed: "<missing>".to_string(),
                    expected: "max_tokens_budget > 0 or budget_limit > 0",
                    remediation_step: "Set metadata.max_tokens_budget > 0 or document Provisioned Throughput budget review.",
                    iac_hint: None,
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

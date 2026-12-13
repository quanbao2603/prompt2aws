//! Cost Optimization pillar rules (`COST-*`).

use std::collections::BTreeMap;

use p2a_schema::Node;

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    doc_policy_u64, is_bedrock_node, is_nat, meta_bool, meta_u64, rule_def, FindingDraft,
    SingleElementFinding,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct NatGatewayCountRule;

impl WellArchitectedRule for NatGatewayCountRule {
    fn id(&self) -> &'static str {
        "COST-NAT-GATEWAY-COUNT-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Medium,
            title: "Review NAT Gateway count and VPC Gateway Endpoints".to_string(),
            description: "Multiple NAT Gateways incur hourly + per-GB processing charges; add S3/DynamoDB VPC Endpoints to reduce egress cost.".to_string(),
            guardrail: false,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        let nat_nodes: Vec<&Node> = ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_nat(n))
            .map(|(_, n)| *n)
            .collect();
        if nat_nodes.len() >= 2 {
            let affected: Vec<String> = nat_nodes.iter().map(|n| n.id.clone()).collect();
            out.push(
                FindingDraft {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity: FindingSeverity::Medium,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: format!(
                        "{} NAT Gateways detected — verify VPC Gateway Endpoints",
                        nat_nodes.len()
                    ),
                    rationale: "NAT Gateways charge hourly + per-GB processed; S3/DynamoDB Gateway Endpoints eliminate NAT processing fees for AWS traffic.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: nat_nodes[0].id.clone(),
                        field: "nat_gateway_count".to_string(),
                        observed: format!("{} NAT Gateways", nat_nodes.len()),
                        expected: "Pair with free S3/DynamoDB VPC Gateway Endpoints".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Add S3 and DynamoDB VPC Gateway Endpoints to bypass NAT Gateway data processing charges.".to_string(),
                        target_id: None,
                        iac_hint: Some("aws_vpc_endpoint (vpc_endpoint_type = \"Gateway\")".to_string()),
                    }],
                    confidence: Confidence::Medium,
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct IdleResourceRule;

impl WellArchitectedRule for IdleResourceRule {
    fn id(&self) -> &'static str {
        "COST-IDLE-RESOURCE-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Low,
            title: "Disconnected or isolated AWS resources may incur idle cost".to_string(),
            description:
                "Resources with zero inbound/outbound architecture edges should be verified for active usage."
                    .to_string(),
            guardrail: false,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            if page.topology.nodes.len() <= 1 {
                continue;
            }
            let mut degree: BTreeMap<&str, usize> = BTreeMap::new();
            for e in &page.topology.edges {
                *degree.entry(e.from.as_str()).or_insert(0) += 1;
                *degree.entry(e.to.as_str()).or_insert(0) += 1;
            }
            let isolated: Vec<String> = page
                .topology
                .nodes
                .iter()
                .filter(|n| degree.get(n.id.as_str()).copied().unwrap_or(0) == 0)
                .map(|n| n.id.clone())
                .collect();
            if !isolated.is_empty() {
                let evidence = isolated
                    .iter()
                    .map(|id| FindingEvidence {
                        element_id: id.clone(),
                        field: "topology.edges".to_string(),
                        observed: "degree = 0".to_string(),
                        expected: "connected via semantic edge or removed if unused".to_string(),
                    })
                    .collect();
                out.push(
                    FindingDraft {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Low,
                        status: FindingStatus::Open,
                        title: format!(
                            "{} isolated node(s) have zero architecture edges",
                            isolated.len()
                        ),
                        affected_ids: isolated,
                        rationale:
                            "Unconnected resources may represent idle or orphaned cloud spend."
                                .to_string(),
                        evidence,
                        remediation: vec![RemediationStep {
                            step: "Connect active services with edges or decommission unused resources."
                                .to_string(),
                            target_id: None,
                            iac_hint: None,
                        }],
                        confidence: Confidence::Medium,
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BudgetExceededRule;

impl WellArchitectedRule for BudgetExceededRule {
    fn id(&self) -> &'static str {
        "COST-BUDGET-EXCEEDED-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::High,
            title: "Estimated monthly AWS cost exceeds configured budget ceiling".to_string(),
            description:
                "Architecture estimated monthly spend exceeds the team's monthly budget guardrail."
                    .to_string(),
            guardrail: true,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        if let (Some(budget), Some(est)) = (
            ctx.options.monthly_budget_usd,
            ctx.options.estimated_monthly_usd,
        ) {
            if est > budget {
                out.push(
                    FindingDraft {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        affected_ids: vec![ctx.canonical.meta.id.clone()],
                        title: format!(
                            "Estimated monthly cost (${est:.2}) exceeds budget (${budget:.2})"
                        ),
                        rationale:
                            "Workload cost estimate breaches the configured monthly budget ceiling."
                                .to_string(),
                        evidence: vec![FindingEvidence {
                            element_id: ctx.canonical.meta.id.clone(),
                            field: "pricing.total_monthly_usd_est".to_string(),
                            observed: format!("${est:.2}/mo"),
                            expected: format!("<= ${budget:.2}/mo"),
                        }],
                        remediation: vec![RemediationStep {
                            step: "Right-size compute/database tiers, leverage Graviton/Spot, or adjust budget policy.".to_string(),
                            target_id: None,
                            iac_hint: None,
                        }],
                        confidence: Confidence::High,
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct UnknownPricingRule;

impl WellArchitectedRule for UnknownPricingRule {
    fn id(&self) -> &'static str {
        "COST-UNKNOWN-PRICING-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Unknown,
            title: "Some resources have unknown pricing (never assumed as $0)".to_string(),
            description: "Resources missing pricing catalog coverage must be reported as unknown rather than zero cost.".to_string(),
            guardrail: false,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        if ctx.options.unpriced_node_ids.is_empty() {
            return;
        }
        let mut affected = ctx.options.unpriced_node_ids.clone();
        affected.sort();
        affected.dedup();
        let evidence = affected
            .iter()
            .map(|id| FindingEvidence {
                element_id: id.clone(),
                field: "pricing.sku".to_string(),
                observed: "<unpriced>".to_string(),
                expected: "explicit pricing SKU or online AWS Price List quote".to_string(),
            })
            .collect();
        out.push(
            FindingDraft {
                rule_id: self.id(),
                pillar: self.pillar(),
                severity: FindingSeverity::Unknown,
                status: FindingStatus::Unknown,
                title: format!("{} resource(s) have unknown pricing coverage", affected.len()),
                affected_ids: affected,
                rationale: "Unknown pricing is never assumed to be $0/mo; review pricing assumptions explicitly.".to_string(),
                evidence,
                remediation: vec![RemediationStep {
                    step: "Attach node pricing SKU/usage_profile metadata or run online AWS Price List comparison.".to_string(),
                    target_id: None,
                    iac_hint: None,
                }],
                confidence: Confidence::Medium,
            }
            .build(ctx.topology_fingerprint),
        );
    }
}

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
        ctx.all_nodes.iter().any(|(_, n)| is_bedrock_node(n))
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

        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_bedrock_node(n)) {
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

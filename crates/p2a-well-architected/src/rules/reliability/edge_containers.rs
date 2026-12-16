//! Edge & Container Reliability rules (`REL-APIGW-THROTTLING-001`, `REL-ECS-MULTIAZ-001`, `REL-EKS-MULTIAZ-001`).

use p2a_schema::{ArchitectureDocument, Node};

use crate::autofix::{edge_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    doc_policy_f64, doc_policy_u64, is_apigw_node, is_ecs_node, is_eks_node, meta_bool, meta_f64,
    meta_u64, node_iac_type, resolved_node_az_count, rule_def, SingleElementFinding,
};
use crate::rules::{
    AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

pub(crate) fn current_apigw_rate_limit(node: &Node) -> Option<f64> {
    meta_f64(&node.metadata, &["throttling_rate_limit", "rate_limit"])
}

pub(crate) fn current_apigw_burst_limit(node: &Node) -> Option<u64> {
    meta_u64(&node.metadata, &["throttling_burst_limit", "burst_limit"])
}

pub(crate) fn policy_apigw_throttling_limits(
    doc: &ArchitectureDocument,
    node: &Node,
) -> Option<(f64, u64)> {
    let rate = meta_f64(
        &node.metadata,
        &[
            "policy_throttling_rate_limit",
            "required_throttling_rate_limit",
            "default_throttling_rate_limit",
        ],
    )
    .or_else(|| {
        doc_policy_f64(
            doc,
            &["apigw_throttling_rate_limit", "throttling_rate_limit"],
        )
    })
    .or_else(|| current_apigw_rate_limit(node).filter(|r| *r > 0.0))?;

    let burst = meta_u64(
        &node.metadata,
        &[
            "policy_throttling_burst_limit",
            "required_throttling_burst_limit",
            "default_throttling_burst_limit",
        ],
    )
    .or_else(|| {
        doc_policy_u64(
            doc,
            &["apigw_throttling_burst_limit", "throttling_burst_limit"],
        )
    })
    .or_else(|| current_apigw_burst_limit(node).filter(|b| *b > 0))?;

    if rate > 0.0 && burst > 0 {
        Some((rate, burst))
    } else {
        None
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ApiGatewayThrottlingRule;

impl WellArchitectedRule for ApiGatewayThrottlingRule {
    fn id(&self) -> &'static str {
        "REL-APIGW-THROTTLING-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }

    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "API Gateway stages should configure explicit rate and burst throttling limits",
            "Requires both throttling_rate_limit > 0 and throttling_burst_limit > 0; throttling_enabled alone is insufficient.",
            false,
        )
    }

    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_apigw_node(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node
            .is_some_and(|n| edge_fixes::can_fix_apigw_throttling(ctx.doc, ctx.finding, n))
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(edge_fixes::fix_apigw_throttling(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_apigw_node(n, ctx.catalog))
        {
            let enabled = meta_bool(&n.metadata, &["throttling_enabled"]);
            let rate = current_apigw_rate_limit(n);
            let burst = current_apigw_burst_limit(n);
            let has_policy = policy_apigw_throttling_limits(ctx.canonical, n).is_some();

            let disabled_or_zero =
                enabled == Some(false) || rate.is_some_and(|r| r <= 0.0) || burst == Some(0);
            if disabled_or_zero {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!("API Gateway '{}' disables or zeroes throttling limits", n.label),
                        rationale: "Unthrottled API Gateway routes can exhaust downstream compute/database capacity during traffic spikes.",
                        field: "metadata.throttling_rate_limit",
                        observed: format!("enabled={enabled:?}, rate={rate:?}, burst={burst:?}"),
                        expected: "throttling_rate_limit > 0 and throttling_burst_limit > 0",
                        remediation_step: "Configure stage default_route_settings throttling_rate_limit and throttling_burst_limit.",
                        iac_hint: Some("aws_apigatewayv2_stage default_route_settings"),
                    }
                    .build(ctx.topology_fingerprint),
                );
                continue;
            }

            if rate.is_some_and(|r| r > 0.0) && burst.is_some_and(|b| b > 0) {
                continue;
            }

            if enabled == Some(true) || rate.is_some() || burst.is_some() || has_policy {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!("API Gateway '{}' has incomplete throttling limits", n.label),
                        rationale: "Both throttling_rate_limit and throttling_burst_limit must be set to enforce stage rate protection.",
                        field: "metadata.throttling_rate_limit / throttling_burst_limit",
                        observed: format!("rate={rate:?}, burst={burst:?}, enabled={enabled:?}"),
                        expected: "both throttling_rate_limit > 0 and throttling_burst_limit > 0",
                        remediation_step: "Set both throttling_rate_limit and throttling_burst_limit (from policy or workload profile).",
                        iac_hint: Some("aws_apigatewayv2_stage default_route_settings"),
                    }
                    .build(ctx.topology_fingerprint),
                );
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
                    title: format!("API Gateway '{}' throttling posture is unknown", n.label),
                    rationale: "Missing throttling_rate_limit and throttling_burst_limit metadata is never assumed compliant.",
                    field: "metadata.throttling_rate_limit",
                    observed: "<missing>".to_string(),
                    expected: "explicit throttling_rate_limit > 0 and throttling_burst_limit > 0",
                    remediation_step: "Specify throttling_rate_limit and throttling_burst_limit in metadata or policy.",
                    iac_hint: Some("aws_apigatewayv2_stage default_route_settings"),
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct EcsMultiAzRule;

impl WellArchitectedRule for EcsMultiAzRule {
    fn id(&self) -> &'static str {
        "REL-ECS-MULTIAZ-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }

    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "ECS workloads should span >= 2 Availability Zones with >= 2 desired tasks",
            "ECS clusters and Fargate services should deploy across >= 2 distinct Availability Zones and avoid single-task SPOFs.",
            false,
        )
    }

    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_ecs_node(n, ctx.catalog))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (page_id, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_ecs_node(n, ctx.catalog))
        {
            let az_count = resolved_node_az_count(ctx, page_id, n);
            let desired = meta_u64(&n.metadata, &["desired_count", "instance_count"]);
            let is_ecs_service = matches!(
                node_iac_type(n),
                Some("aws_ecs_service" | "AWS::ECS::Service")
            );

            if az_count.is_some_and(|c| c <= 1) || desired.is_some_and(|d| d <= 1) {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!("ECS workload '{}' lacks Multi-AZ redundancy", n.label),
                        rationale: "Running ECS services in a single Availability Zone or with desired_count <= 1 creates an AZ-level SPOF.",
                        field: "metadata.az_count / metadata.desired_count",
                        observed: format!("az_count={az_count:?}, desired_count={desired:?}"),
                        expected: ">= 2 distinct Availability Zones and desired_count >= 2",
                        remediation_step: "Distribute ECS subnets across >= 2 distinct Availability Zones and set desired_count >= 2.",
                        iac_hint: Some("network_configuration.subnets across >= 2 AZs; desired_count >= 2"),
                    }
                    .build(ctx.topology_fingerprint),
                );
                continue;
            }

            if az_count.is_some_and(|c| c >= 2)
                && (desired.is_some_and(|d| d >= 2) || (desired.is_none() && !is_ecs_service))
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
                    title: format!("ECS workload '{}' Multi-AZ posture is unknown", n.label),
                    rationale: "Cannot verify distinct Availability Zone span or desired_count without explicit AZ/subnet metadata.",
                    field: "metadata.az_count",
                    observed: format!("az_count={az_count:?}, desired_count={desired:?}"),
                    expected: "az_count >= 2 (or subnets in >= 2 AZs) and desired_count >= 2",
                    remediation_step: "Place workload across >= 2 AZ subnets or record az_count and desired_count metadata.",
                    iac_hint: Some("network_configuration.subnets across >= 2 AZs"),
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct EksMultiAzRule;

impl WellArchitectedRule for EksMultiAzRule {
    fn id(&self) -> &'static str {
        "REL-EKS-MULTIAZ-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }

    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "EKS clusters and node groups must span >= 2 Availability Zones",
            "Amazon EKS clusters and managed node groups must reference subnets across >= 2 distinct Availability Zones.",
            false,
        )
    }

    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_eks_node(n, ctx.catalog))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (page_id, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_eks_node(n, ctx.catalog))
        {
            match resolved_node_az_count(ctx, page_id, n) {
                Some(c) if c >= 2 => {}
                Some(c) => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!("EKS workload '{}' spans only {c} Availability Zone", n.label),
                        rationale: "Single-AZ EKS clusters/node groups fail completely during an Availability Zone outage.",
                        field: "metadata.az_count",
                        observed: format!("{c} AZ"),
                        expected: ">= 2 distinct Availability Zones",
                        remediation_step: "Configure vpc_config.subnet_ids across >= 2 distinct Availability Zones.",
                        iac_hint: Some("aws_eks_cluster vpc_config.subnet_ids across >= 2 AZs"),
                    }
                    .build(ctx.topology_fingerprint),
                ),
                None => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        confidence: Confidence::Low,
                        element_id: &n.id,
                        title: format!("EKS workload '{}' Multi-AZ posture is unknown", n.label),
                        rationale: "Missing AZ or multi-AZ subnet evidence cannot be assumed compliant.",
                        field: "metadata.az_count",
                        observed: "<missing>".to_string(),
                        expected: ">= 2 distinct Availability Zones",
                        remediation_step: "Specify subnet_ids in >= 2 AZs or az_count >= 2 in metadata.",
                        iac_hint: Some("aws_eks_cluster vpc_config.subnet_ids"),
                    }
                    .build(ctx.topology_fingerprint),
                ),
            }
        }
    }
}

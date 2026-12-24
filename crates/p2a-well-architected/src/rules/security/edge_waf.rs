//! Regional ALB/API Gateway WAFv2 attachment rule (`SEC-EDGE-WAF-001`).

use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_alb_or_nlb, is_apigw_node, is_cloudfront_node, is_real_identifier, meta_bool, meta_str,
    rule_def, SingleElementFinding,
};
use crate::rules::{
    has_direct_waf_traffic_edge, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct EdgeWafAttachmentRule;

impl WellArchitectedRule for EdgeWafAttachmentRule {
    fn id(&self) -> &'static str {
        "SEC-EDGE-WAF-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Public ALB and API Gateway endpoints should attach AWS WAFv2",
            "Regional Application Load Balancers and API Gateways should associate an AWS WAFv2 WebACL for L7 protection.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| {
            (is_apigw_node(n, ctx.catalog) || is_alb_or_nlb(n, ctx.catalog))
                && !is_cloudfront_node(n, ctx.catalog)
        })
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            for n in page.topology.nodes.iter().filter(|n| {
                (is_apigw_node(n, ctx.catalog) || is_alb_or_nlb(n, ctx.catalog))
                    && !is_cloudfront_node(n, ctx.catalog)
            }) {
                let waf_enabled = meta_bool(&n.metadata, &["waf_enabled"]);
                let raw_acl = meta_str(&n.metadata, &["waf_web_acl_id", "web_acl_id"]);
                let has_acl = raw_acl.is_some_and(is_real_identifier);
                let has_waf_topo = has_direct_waf_traffic_edge(page, &n.id, ctx.catalog);
                if waf_enabled != Some(false) && (has_acl || has_waf_topo) {
                    continue;
                }
                let (status, severity, conf, obs, suffix) = match (waf_enabled, raw_acl) {
                    (Some(false), _) => (
                        FindingStatus::Open,
                        FindingSeverity::Medium,
                        Confidence::High,
                        "waf_enabled=false".to_string(),
                        "disabled",
                    ),
                    (Some(true), _) => (
                        FindingStatus::Open,
                        FindingSeverity::Medium,
                        Confidence::High,
                        "waf_enabled=true without verified WebACL association".to_string(),
                        "unverified",
                    ),
                    (None, Some(raw)) => (
                        FindingStatus::Open,
                        FindingSeverity::Medium,
                        Confidence::High,
                        format!("invalid or placeholder WebACL id: {raw}"),
                        "misconfigured",
                    ),
                    (None, None) => (
                        FindingStatus::Unknown,
                        FindingSeverity::Unknown,
                        Confidence::Low,
                        "<missing>".to_string(),
                        "unknown",
                    ),
                };
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity,
                        status,
                        confidence: conf,
                        element_id: &n.id,
                        title: format!("Edge endpoint '{}' AWS WAF attachment is {suffix}", n.label),
                        rationale: "Public ALB and API Gateway stages without AWS WAFv2 lack OWASP/rate-limiting protection.",
                        field: "metadata.waf_web_acl_id",
                        observed: obs.to_string(),
                        expected: "waf_web_acl_id or connected AWS WAFv2 node",
                        remediation_step: "Associate an aws_wafv2_web_acl with the ALB or API Gateway stage.",
                        iac_hint: Some("aws_wafv2_web_acl_association"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

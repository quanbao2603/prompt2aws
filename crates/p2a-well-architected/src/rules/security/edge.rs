//! Edge & API Security rules (`SEC-APIGW-AUTH-001`, `SEC-CLOUDFRONT-OAC-001`, `SEC-CLOUDFRONT-WAF-001`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitecturePage, EdgeDirection, Node};

use crate::autofix::{edge_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_cloudfront_node, is_real_identifier, is_s3, is_waf_node, meta_bool, meta_str, rule_def,
    SingleElementFinding,
};
use crate::rules::{
    has_direct_waf_traffic_edge, AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext,
    WellArchitectedRule,
};

pub use super::apigw::ApiGatewayAuthRule;

pub(crate) fn connected_waf_nodes<'a>(
    page: &'a ArchitecturePage,
    cf: &Node,
    by_id: &BTreeMap<&'a str, &'a Node>,
    catalog: &CatalogRegistry,
) -> Vec<&'a Node> {
    page.topology
        .edges
        .iter()
        .filter(|edge| {
            edge.relation == Some(p2a_schema::EdgeRelation::Traffic)
                && (edge.from == cf.id || edge.to == cf.id)
        })
        .filter_map(|edge| {
            let peer_id = if edge.from == cf.id {
                edge.to.as_str()
            } else {
                edge.from.as_str()
            };
            by_id.get(peer_id).copied()
        })
        .filter(|node| is_waf_node(node, catalog))
        .fold(Vec::new(), |mut nodes, node| {
            if !nodes.iter().any(|existing: &&Node| existing.id == node.id) {
                nodes.push(node);
            }
            nodes
        })
}

fn nodes_by_id_map(page: &ArchitecturePage) -> BTreeMap<&str, &Node> {
    page.topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect()
}

pub(crate) fn cloudfront_s3_targets<'a>(
    page: &'a ArchitecturePage,
    cf: &Node,
    by_id: &BTreeMap<&'a str, &'a Node>,
    catalog: &CatalogRegistry,
) -> Vec<&'a Node> {
    let mut out = Vec::new();
    for edge in &page.topology.edges {
        let target_id = if edge.from == cf.id {
            edge.to.as_str()
        } else if edge.direction == EdgeDirection::Bidirectional && edge.to == cf.id {
            edge.from.as_str()
        } else {
            continue;
        };
        if let Some(target) = by_id.get(target_id).copied() {
            if is_s3(target, catalog) && !out.iter().any(|n: &&Node| n.id == target.id) {
                out.push(target);
            }
        }
    }
    out
}

fn s3_has_oac_bucket_evidence(s3: &Node) -> Option<bool> {
    let pab = meta_bool(
        &s3.metadata,
        &["public_access_block", "block_public_access"],
    );
    if pab == Some(false) {
        return Some(false);
    }
    let has_oac_policy = meta_bool(
        &s3.metadata,
        &["oac_bucket_policy", "cloudfront_oac_policy_verified"],
    ) == Some(true)
        || meta_str(&s3.metadata, &["bucket_policy_principal", "bucket_policy"])
            .is_some_and(|p| p.to_ascii_lowercase().contains("cloudfront.amazonaws.com"));
    if pab == Some(true) || has_oac_policy {
        Some(true)
    } else {
        None
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CloudFrontOacRule;

impl WellArchitectedRule for CloudFrontOacRule {
    fn id(&self) -> &'static str {
        "SEC-CLOUDFRONT-OAC-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "CloudFront distributions with S3 origins must enforce Origin Access Control (OAC)",
            "CloudFront-to-S3 origins require a concrete origin_access_control reference and S3 public access block / OAC bucket policy evidence; oac_enabled alone is insufficient.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.canonical.pages.iter().any(|page| {
            let by_id = nodes_by_id_map(page);
            page.topology.nodes.iter().any(|n| {
                is_cloudfront_node(n, ctx.catalog)
                    && !cloudfront_s3_targets(page, n, &by_id, ctx.catalog).is_empty()
            })
        })
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node.is_some_and(|n| {
            edge_fixes::can_fix_cloudfront_oac(ctx.doc, ctx.finding, n, ctx.catalog)
        })
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(edge_fixes::fix_cloudfront_oac(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let by_id = nodes_by_id_map(page);
            for cf in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_cloudfront_node(n, ctx.catalog))
            {
                let s3_targets = cloudfront_s3_targets(page, cf, &by_id, ctx.catalog);
                if s3_targets.is_empty() {
                    continue;
                }
                let oac_enabled = meta_bool(&cf.metadata, &["oac_enabled"]);
                let raw_oac = meta_str(
                    &cf.metadata,
                    &[
                        "origin_access_control",
                        "origin_access_control_id",
                        "oac_id",
                    ],
                )
                .map(str::trim);
                let valid_oac = raw_oac.filter(|s| is_real_identifier(s));
                let s3_states: Vec<Option<bool>> = s3_targets
                    .iter()
                    .map(|s| s3_has_oac_bucket_evidence(s))
                    .collect();
                let any_s3_unsafe = s3_states.contains(&Some(false));
                let all_s3_ok = s3_states.iter().all(|s| *s == Some(true));

                if oac_enabled == Some(false)
                    || any_s3_unsafe
                    || raw_oac.is_some_and(|s| !is_real_identifier(s))
                    || (oac_enabled == Some(true) && valid_oac.is_none())
                {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &cf.id,
                            title: format!(
                                "CloudFront '{}' serving S3 lacks complete Origin Access Control (OAC)",
                                cf.label
                            ),
                            rationale: "Serving S3 via CloudFront without concrete OAC association and S3 public access block allows bypassing CDN controls.",
                            field: "metadata.origin_access_control",
                            observed: format!(
                                "oac_enabled={oac_enabled:?}, origin_access_control={raw_oac:?}, s3_public={any_s3_unsafe}"
                            ),
                            expected: "concrete origin_access_control + S3 public_access_block=true / OAC policy",
                            remediation_step: "Attach an Origin Access Control (OAC) to CloudFront and keep S3 Block Public Access enabled.",
                            iac_hint: Some("aws_cloudfront_origin_access_control + aws_s3_bucket_policy"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                } else if valid_oac.is_some() && all_s3_ok {
                    // Valid OAC + S3 evidence
                } else {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Unknown,
                            status: FindingStatus::Unknown,
                            confidence: Confidence::Low,
                            element_id: &cf.id,
                            title: format!("CloudFront '{}' OAC posture for S3 origin is unknown", cf.label),
                            rationale: "Missing origin_access_control or S3 bucket policy/public-access evidence is never assumed compliant.",
                            field: "metadata.origin_access_control",
                            observed: "<missing OAC or S3 evidence>".to_string(),
                            expected: "explicit origin_access_control and S3 public_access_block=true",
                            remediation_step: "Document origin_access_control on CloudFront and public_access_block on the origin S3 bucket.",
                            iac_hint: Some("aws_cloudfront_origin_access_control"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CloudFrontWafRule;

impl WellArchitectedRule for CloudFrontWafRule {
    fn id(&self) -> &'static str {
        "SEC-CLOUDFRONT-WAF-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "CloudFront distributions should attach an AWS WAF WebACL",
            "CloudFront distributions should associate an explicit waf_web_acl_id or connect an AWS WAF node in topology; waf_enabled=true alone without WebACL or WAF topology evidence does not pass.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_cloudfront_node(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node.is_some_and(|n| {
            edge_fixes::can_fix_cloudfront_waf(ctx.doc, ctx.finding, n, ctx.catalog)
        })
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(edge_fixes::fix_cloudfront_waf(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            for cf in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_cloudfront_node(n, ctx.catalog))
            {
                let waf_enabled = meta_bool(&cf.metadata, &["waf_enabled"]);
                let raw_acl =
                    meta_str(&cf.metadata, &["waf_web_acl_id", "web_acl_id"]).map(str::trim);
                let valid_acl = raw_acl.filter(|s| is_real_identifier(s));
                let has_waf_topo = has_direct_waf_traffic_edge(page, &cf.id, ctx.catalog);

                if waf_enabled == Some(false) {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &cf.id,
                            title: format!("CloudFront '{}' disables AWS WAF protection", cf.label),
                            rationale: "Public CloudFront distributions without AWS WAF lack L7 exploit and bot mitigation.",
                            field: "metadata.waf_web_acl_id",
                            observed: "waf_enabled=false".to_string(),
                            expected: "non-placeholder waf_web_acl_id",
                            remediation_step: "Associate an AWS WAFv2 WebACL (waf_web_acl_id) with the CloudFront distribution.",
                            iac_hint: Some("web_acl_id on aws_cloudfront_distribution"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                } else if valid_acl.is_some() {
                    // Valid WebACL association
                } else if raw_acl.is_some() {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &cf.id,
                            title: format!("CloudFront '{}' lacks explicit waf_web_acl_id", cf.label),
                            rationale: "Placeholder or disabled waf_web_acl_id values do not prove a concrete WebACL is attached to the distribution.",
                            field: "metadata.waf_web_acl_id",
                            observed: raw_acl.unwrap_or_default().to_string(),
                            expected: "concrete waf_web_acl_id",
                            remediation_step: "Bind waf_web_acl_id from the associated AWS WAF WebACL.",
                            iac_hint: Some("web_acl_id = aws_wafv2_web_acl.<name>.arn"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                } else if has_waf_topo {
                    // WAF attachment is present via direct edge or parent/sibling topology edge.
                } else if waf_enabled == Some(true) {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &cf.id,
                            title: format!("CloudFront '{}' lacks explicit waf_web_acl_id", cf.label),
                            rationale: "A standalone waf_enabled=true flag without waf_web_acl_id or a connected AWS WAF node does not prove WebACL attachment.",
                            field: "metadata.waf_web_acl_id",
                            observed: "waf_enabled=true without waf_web_acl_id".to_string(),
                            expected: "concrete waf_web_acl_id or connected AWS WAF node",
                            remediation_step: "Bind waf_web_acl_id from the associated AWS WAF WebACL.",
                            iac_hint: Some("web_acl_id = aws_wafv2_web_acl.<name>.arn"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                } else {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Unknown,
                            status: FindingStatus::Unknown,
                            confidence: Confidence::Low,
                            element_id: &cf.id,
                            title: format!("CloudFront '{}' AWS WAF posture is unknown", cf.label),
                            rationale: "Missing waf_web_acl_id and waf_enabled metadata is reported as Unknown.",
                            field: "metadata.waf_web_acl_id",
                            observed: "<missing>".to_string(),
                            expected: "explicit waf_web_acl_id",
                            remediation_step: "Specify waf_web_acl_id on the CloudFront distribution or connect an AWS WAF WebACL node.",
                            iac_hint: Some("web_acl_id on aws_cloudfront_distribution"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
            }
        }
    }
}

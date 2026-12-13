//! Edge & API Security rules (`SEC-APIGW-AUTH-001`, `SEC-CLOUDFRONT-OAC-001`, `SEC-CLOUDFRONT-WAF-001`).

use std::collections::BTreeMap;

use p2a_schema::{ArchitecturePage, EdgeDirection, EdgeRelation, Node};

use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_apigw_node, is_cloudfront_node, is_cognito_or_authorizer_node, is_iam, is_lambda,
    is_real_identifier, is_s3, is_waf_node, meta_bool, meta_str, rule_def, SingleElementFinding,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

fn nodes_by_id_map(page: &ArchitecturePage) -> BTreeMap<&str, &Node> {
    page.topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect()
}

fn is_valid_apigw_authorizer_type(norm_upper: &str) -> bool {
    matches!(
        norm_upper,
        "JWT"
            | "IAM"
            | "AWS_IAM"
            | "COGNITO"
            | "COGNITO_USER_POOLS"
            | "LAMBDA"
            | "REQUEST"
            | "CUSTOM"
    )
}

fn is_disabled_apigw_authorizer(norm_upper: &str) -> bool {
    norm_upper.is_empty() || matches!(norm_upper, "NONE" | "OPEN" | "PUBLIC" | "DISABLED")
}

fn apigw_has_auth_edge(
    node: &Node,
    page: &ArchitecturePage,
    by_id: &BTreeMap<&str, &Node>,
) -> bool {
    page.topology.edges.iter().any(|e| {
        if e.relation != Some(EdgeRelation::Auth) {
            return false;
        }
        let peer_id = if e.from == node.id {
            e.to.as_str()
        } else if e.to == node.id {
            e.from.as_str()
        } else {
            return false;
        };
        by_id
            .get(peer_id)
            .copied()
            .is_some_and(|p| is_cognito_or_authorizer_node(p) || is_iam(p) || is_lambda(p))
    })
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ApiGatewayAuthRule;

impl WellArchitectedRule for ApiGatewayAuthRule {
    fn id(&self) -> &'static str {
        "SEC-APIGW-AUTH-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Critical,
            "API Gateway endpoints must enforce a non-NONE authorizer",
            "Amazon API Gateway APIs must configure JWT, IAM, Cognito, or Lambda authorizers (or an Auth edge to Cognito/Authorizer); authorizer_type = NONE is a critical guardrail violation.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_apigw_node(n))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let by_id = nodes_by_id_map(page);
            for n in page.topology.nodes.iter().filter(|n| is_apigw_node(n)) {
                let auth_enabled =
                    meta_bool(&n.metadata, &["auth_enabled", "authorization_enabled"]);
                let raw_type = meta_str(
                    &n.metadata,
                    &["authorizer_type", "authorization_type", "auth_type"],
                )
                .map(|s| s.trim().to_ascii_uppercase());
                let has_auth_edge = apigw_has_auth_edge(n, page, &by_id);

                if auth_enabled == Some(false)
                    || raw_type
                        .as_deref()
                        .is_some_and(is_disabled_apigw_authorizer)
                {
                    let observed = raw_type.unwrap_or_else(|| "auth_enabled=false".to_string());
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Critical,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &n.id,
                            title: format!("API Gateway '{}' has unauthenticated (NONE) access", n.label),
                            rationale: "Unauthenticated API Gateway endpoints expose backend compute and data directly to public callers.",
                            field: "metadata.authorizer_type",
                            observed,
                            expected: "JWT, IAM, COGNITO, or LAMBDA",
                            remediation_step: "Configure an explicit API Gateway authorizer (JWT, IAM, Cognito, or Lambda).",
                            iac_hint: Some("aws_apigatewayv2_authorizer"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                } else if raw_type
                    .as_deref()
                    .is_some_and(is_valid_apigw_authorizer_type)
                    || (raw_type.is_none() && has_auth_edge)
                {
                    // Authenticated API Gateway
                } else {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Unknown,
                            status: FindingStatus::Unknown,
                            confidence: Confidence::Low,
                            element_id: &n.id,
                            title: format!("API Gateway '{}' authorization mode is unknown", n.label),
                            rationale: "Missing authorizer_type metadata or Cognito/Authorizer auth edge cannot be treated as authenticated.",
                            field: "metadata.authorizer_type",
                            observed: raw_type.unwrap_or_else(|| "<missing>".to_string()),
                            expected: "JWT | IAM | COGNITO | LAMBDA (or Auth edge to Cognito/Authorizer)",
                            remediation_step: "Specify metadata.authorizer_type or attach an Auth edge to Cognito/Authorizer.",
                            iac_hint: Some("aws_apigatewayv2_authorizer"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
            }
        }
    }
}

pub(crate) fn cloudfront_s3_targets<'a>(
    page: &'a ArchitecturePage,
    cf: &Node,
    by_id: &BTreeMap<&'a str, &'a Node>,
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
            if is_s3(target) && !out.iter().any(|n: &&Node| n.id == target.id) {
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
                is_cloudfront_node(n) && !cloudfront_s3_targets(page, n, &by_id).is_empty()
            })
        })
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let by_id = nodes_by_id_map(page);
            for cf in page.topology.nodes.iter().filter(|n| is_cloudfront_node(n)) {
                let s3_targets = cloudfront_s3_targets(page, cf, &by_id);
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

pub(crate) fn connected_waf_nodes<'a>(
    page: &'a ArchitecturePage,
    cf: &Node,
    by_id: &BTreeMap<&'a str, &'a Node>,
) -> Vec<&'a Node> {
    let mut out = Vec::new();
    for e in &page.topology.edges {
        let peer_id = if e.from == cf.id {
            e.to.as_str()
        } else if e.to == cf.id {
            e.from.as_str()
        } else {
            continue;
        };
        if let Some(peer) = by_id.get(peer_id).copied() {
            if is_waf_node(peer) && !out.iter().any(|n: &&Node| n.id == peer.id) {
                out.push(peer);
            }
        }
    }
    out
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
            "CloudFront distributions require an explicit waf_web_acl_id association; a WAF node edge or waf_enabled=true boolean alone does not prove WebACL attachment.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_cloudfront_node(n))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let by_id = nodes_by_id_map(page);
            for cf in page.topology.nodes.iter().filter(|n| is_cloudfront_node(n)) {
                let waf_enabled = meta_bool(&cf.metadata, &["waf_enabled"]);
                let raw_acl =
                    meta_str(&cf.metadata, &["waf_web_acl_id", "web_acl_id"]).map(str::trim);
                let valid_acl = raw_acl.filter(|s| is_real_identifier(s));
                let has_waf_edge = !connected_waf_nodes(page, cf, &by_id).is_empty();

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
                } else if waf_enabled == Some(true) || has_waf_edge || raw_acl.is_some() {
                    let observed = if raw_acl.is_some() {
                        raw_acl.unwrap_or_default().to_string()
                    } else if has_waf_edge {
                        "WAF edge present without waf_web_acl_id".to_string()
                    } else {
                        "waf_enabled=true without waf_web_acl_id".to_string()
                    };
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &cf.id,
                            title: format!("CloudFront '{}' lacks explicit waf_web_acl_id", cf.label),
                            rationale: "A WAF node edge or waf_enabled=true flag does not prove a concrete WebACL is attached to the distribution.",
                            field: "metadata.waf_web_acl_id",
                            observed,
                            expected: "concrete waf_web_acl_id",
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

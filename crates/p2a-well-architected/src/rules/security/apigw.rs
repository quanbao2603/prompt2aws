//! API Gateway Security rule (`SEC-APIGW-AUTH-001`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitecturePage, EdgeRelation, Node};

use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_apigw_node, is_cognito_or_authorizer_node, is_iam, is_lambda, meta_bool, meta_str, rule_def,
    SingleElementFinding,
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
    catalog: &CatalogRegistry,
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
        by_id.get(peer_id).copied().is_some_and(|p| {
            is_cognito_or_authorizer_node(p, catalog) || is_iam(p, catalog) || is_lambda(p, catalog)
        })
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
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_apigw_node(n, ctx.catalog))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let by_id = nodes_by_id_map(page);
            for n in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_apigw_node(n, ctx.catalog))
            {
                let auth_enabled = meta_bool(
                    &n.metadata,
                    &[
                        "auth_enabled",
                        "authorization_enabled",
                        "authorizer_configured",
                    ],
                );
                let raw_type = meta_str(
                    &n.metadata,
                    &["authorizer_type", "authorization_type", "auth_type"],
                )
                .map(|s| s.trim().to_ascii_uppercase());
                let has_auth_edge = apigw_has_auth_edge(n, page, &by_id, ctx.catalog);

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
                    || (raw_type.is_none() && (has_auth_edge || auth_enabled == Some(true)))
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

//! Security rules for public exposure & network ingress (`SEC-S3-*`, `SEC-SG-*`, `SEC-PUBLIC-DATABASE-*`).

use p2a_schema::ContainerKind;

use crate::autofix::{security_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    container_ancestors_public, is_rds_or_db, is_s3, meta_bool, meta_str, meta_u64, rule_def,
    SingleElementFinding,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct S3PublicAccessRule;

impl WellArchitectedRule for S3PublicAccessRule {
    fn id(&self) -> &'static str {
        "SEC-S3-PUBLIC-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "S3 bucket public access block must be enabled",
            "Amazon S3 buckets should explicitly enable Block Public Access and avoid wildcard bucket policies.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_s3(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(security_fixes::fix_s3_public_access(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_s3(n, ctx.catalog)) {
            match meta_bool(&n.metadata, &["public_access_block", "block_public_access"]) {
                Some(true) => {}
                Some(false) => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!("S3 bucket '{}' disables Block Public Access", n.label),
                        rationale: "Publicly readable or writable S3 buckets are a leading cause of cloud data exposure.",
                        field: "metadata.public_access_block",
                        observed: "false".to_string(),
                        expected: "true",
                        remediation_step: "Set public_access_block = true and serve web assets via CloudFront OAC instead.",
                        iac_hint: Some("aws_s3_bucket_public_access_block with all 4 block flags = true"),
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
                        title: format!("S3 bucket '{}' public access posture is unknown", n.label),
                        rationale: "Missing public_access_block metadata is never treated as pass; verify bucket policy and Block Public Access.",
                        field: "metadata.public_access_block",
                        observed: "<missing>".to_string(),
                        expected: "true",
                        remediation_step: "Explicitly record public_access_block: true in metadata or import Terraform/AWS bucket configuration.",
                        iac_hint: Some("Add aws_s3_bucket_public_access_block"),
                    }
                    .build(ctx.topology_fingerprint),
                ),
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SecurityGroupPublicIngressRule;

impl WellArchitectedRule for SecurityGroupPublicIngressRule {
    fn id(&self) -> &'static str {
        "SEC-SG-PUBLIC-INGRESS-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "Security group should not expose sensitive ports to 0.0.0.0/0",
            "SSH (22), RDP (3389), and database ports must not allow unrestricted public internet ingress.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_containers
            .iter()
            .any(|(_, c)| matches!(c.kind, ContainerKind::SecurityGroup))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, c) in ctx
            .all_containers
            .iter()
            .filter(|(_, c)| matches!(c.kind, ContainerKind::SecurityGroup))
        {
            let cidr = meta_str(&c.metadata, &["ingress_cidr", "cidr_blocks"]);
            let port = meta_u64(&c.metadata, &["ingress_port", "from_port"]);
            match cidr {
                Some(v) if v.contains("0.0.0.0/0") || v.contains("::/0") => {
                    let sensitive =
                        matches!(port, Some(22 | 3389 | 3306 | 5432 | 6379 | 27017))
                            || port.is_none();
                    if sensitive {
                        out.push(
                            SingleElementFinding {
                                rule_id: self.id(),
                                pillar: self.pillar(),
                                severity: FindingSeverity::High,
                                status: FindingStatus::Open,
                                confidence: Confidence::High,
                                element_id: &c.id,
                                title: format!(
                                    "Security group '{}' allows 0.0.0.0/0 public ingress",
                                    c.label
                                ),
                                rationale: "Unrestricted public ingress exposes management or data ports directly to internet scanners.",
                                field: "metadata.ingress_cidr",
                                observed: format!("{v} (port={port:?})"),
                                expected: "restricted VPC CIDR or upstream security group ID",
                                remediation_step: "Restrict ingress to internal VPC CIDRs or use AWS Systems Manager Session Manager instead of SSH.",
                                iac_hint: Some("Replace cidr_blocks = [\"0.0.0.0/0\"] with security_groups = [aws_security_group.alb.id]"),
                            }
                            .build(ctx.topology_fingerprint),
                        );
                    }
                }
                Some(_) => {}
                None => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        confidence: Confidence::Low,
                        element_id: &c.id,
                        title: format!("Security group '{}' ingress rules are unknown", c.label),
                        rationale:
                            "Security group lacks ingress_cidr metadata; cannot verify public exposure.",
                        field: "metadata.ingress_cidr",
                        observed: "<missing>".to_string(),
                        expected: "explicit ingress CIDR / port rules",
                        remediation_step:
                            "Populate ingress_cidr/ingress_port metadata or import aws_security_group rules.",
                        iac_hint: None,
                    }
                    .build(ctx.topology_fingerprint),
                ),
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PublicDatabaseRule;

impl WellArchitectedRule for PublicDatabaseRule {
    fn id(&self) -> &'static str {
        "SEC-PUBLIC-DATABASE-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Critical,
            "Database must not be placed in a public subnet or exposed publicly",
            "RDS, Aurora, and ElastiCache workloads must reside in private isolated subnets.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, node)| is_rds_or_db(node, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(security_fixes::fix_public_database(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (page_id, node) in ctx
            .all_nodes
            .iter()
            .filter(|(_, node)| is_rds_or_db(node, ctx.catalog))
        {
            let containers = ctx.container_maps.get(*page_id);
            let in_public = containers
                .is_some_and(|map| container_ancestors_public(node.parent.as_deref(), map));
            let publicly_accessible = meta_bool(&node.metadata, &["publicly_accessible"]);
            if in_public || publicly_accessible == Some(true) {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Critical,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &node.id,
                        title: format!(
                            "Database '{}' is placed in a public subnet or publicly accessible",
                            node.label
                        ),
                        rationale: "Exposing databases directly to public subnets creates severe unauthorized access risk.",
                        field: "parent / metadata.publicly_accessible",
                        observed: format!(
                            "in_public_subnet={in_public}, publicly_accessible={}",
                            publicly_accessible
                                .map(|value| value.to_string())
                                .unwrap_or_else(|| "<missing>".to_string())
                        ),
                        expected: "private_subnet and publicly_accessible=false",
                        remediation_step: "Move database into a private_subnet container and set publicly_accessible = false.",
                        iac_hint: Some("publicly_accessible = false; db_subnet_group_name = private subnets"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            } else if publicly_accessible.is_none() {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        confidence: Confidence::Low,
                        element_id: &node.id,
                        title: format!("Database '{}' public access is unverified", node.label),
                        rationale: "A private subnet placement alone does not prove the database PubliclyAccessible configuration is disabled.",
                        field: "metadata.publicly_accessible",
                        observed: "<missing>".to_string(),
                        expected: "explicit false from IaC or AWS configuration",
                        remediation_step: "Import IaC/AWS configuration or explicitly record publicly_accessible=false.",
                        iac_hint: Some("publicly_accessible = false"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

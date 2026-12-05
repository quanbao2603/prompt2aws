//! Security pillar rules (`SEC-*`).

use p2a_schema::ContainerKind;
use p2a_security_core::Redactor;

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    container_ancestors_public, is_iam, is_public_entry, is_rds_or_db, is_s3,
    is_stateful_storage_or_db, meta_bool, meta_str, meta_u64, rule_def, FindingDraft,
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
        ctx.all_nodes.iter().any(|(_, n)| is_s3(n))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_s3(n)) {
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
pub struct IamWildcardRule;

impl WellArchitectedRule for IamWildcardRule {
    fn id(&self) -> &'static str {
        "SEC-IAM-WILDCARD-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "IAM policy must avoid wildcard (*) actions or resources",
            "IAM roles and policies should enforce least privilege rather than '*' actions/resources.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_iam(n))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_iam(n)) {
            let policy_raw = n
                .metadata
                .get("policy")
                .or_else(|| n.metadata.get("actions"));
            match policy_raw {
                Some(val) => {
                    let s = val.to_string();
                    if s.contains("\"*\"") || s.contains(":*") {
                        out.push(
                            SingleElementFinding {
                                rule_id: self.id(),
                                pillar: self.pillar(),
                                severity: FindingSeverity::High,
                                status: FindingStatus::Open,
                                confidence: Confidence::High,
                                element_id: &n.id,
                                title: format!("IAM entity '{}' contains wildcard privileges", n.label),
                                rationale: "Wildcard IAM actions or resources violate AWS least-privilege security principles.",
                                field: "metadata.policy",
                                observed: "contains '*' wildcard".to_string(),
                                expected: "scoped service actions and specific ARNs",
                                remediation_step: "Replace wildcard actions/resources with explicit least-privilege ARNs.",
                                iac_hint: Some("Use aws_iam_policy_document with scoped actions & resources"),
                            }
                            .build(ctx.topology_fingerprint),
                        );
                    }
                }
                None => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        confidence: Confidence::Low,
                        element_id: &n.id,
                        title: format!("IAM policy scope for '{}' is unknown", n.label),
                        rationale: "IAM node lacks policy metadata; cannot confirm least privilege.",
                        field: "metadata.policy",
                        observed: "<missing>".to_string(),
                        expected: "explicit policy actions/resources",
                        remediation_step: "Attach least-privilege policy metadata or import IAM policy from Terraform/AWS.",
                        iac_hint: None,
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
pub struct EncryptionAtRestRule;

impl WellArchitectedRule for EncryptionAtRestRule {
    fn id(&self) -> &'static str {
        "SEC-ENCRYPTION-MISSING-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "Stateful storage and databases must enable encryption at rest",
            "RDS, DynamoDB, S3, SQS, and EFS resources should specify KMS or managed encryption at rest.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_stateful_storage_or_db(n))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_stateful_storage_or_db(n))
        {
            match meta_bool(
                &n.metadata,
                &["encrypted", "storage_encrypted", "kms_encrypted"],
            ) {
                Some(true) => {}
                Some(false) => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!(
                            "Stateful resource '{}' disables encryption at rest",
                            n.label
                        ),
                        rationale:
                            "Unencrypted data stores violate security and compliance baselines.",
                        field: "metadata.storage_encrypted",
                        observed: "false".to_string(),
                        expected: "true (KMS CMK or AWS-managed key)",
                        remediation_step: "Enable storage_encrypted = true with a KMS key.",
                        iac_hint: Some("storage_encrypted = true"),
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
                        title: format!("Encryption at rest for '{}' is unspecified", n.label),
                        rationale:
                            "Missing encryption metadata is marked unknown rather than passed silently.",
                        field: "metadata.storage_encrypted",
                        observed: "<missing>".to_string(),
                        expected: "true",
                        remediation_step:
                            "Document encrypted: true / kms_key_id in node metadata.",
                        iac_hint: Some("storage_encrypted = true"),
                    }
                    .build(ctx.topology_fingerprint),
                ),
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SecretsExposureRule;

impl WellArchitectedRule for SecretsExposureRule {
    fn id(&self) -> &'static str {
        "SEC-SECRETS-EXPOSURE-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Critical,
            "Plaintext secrets or credentials detected in architecture metadata",
            "Architecture documents must never embed AWS access keys, bearer tokens, private keys, or plaintext passwords.",
            true,
        )
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        let redactor = Redactor::new();
        let mut secret_hits: Vec<(String, String)> = Vec::new();
        for (_, n) in &ctx.all_nodes {
            let blob = serde_json::json!({
                "label": n.label,
                "subtitle": n.subtitle,
                "metadata": n.metadata,
                "custom_data": n.custom_data,
            })
            .to_string();
            let (_, rep) = redactor.redact_text(&blob);
            if rep.redacted_count > 0 {
                secret_hits.push((
                    n.id.clone(),
                    format!("{} secret pattern(s) matched", rep.redacted_count),
                ));
            }
        }
        if !secret_hits.is_empty() {
            let affected: Vec<String> = secret_hits.iter().map(|(id, _)| id.clone()).collect();
            let evidence = secret_hits
                .into_iter()
                .map(|(id, obs)| FindingEvidence {
                    element_id: id,
                    field: "metadata/label".to_string(),
                    observed: obs,
                    expected: "0 plaintext secret patterns; reference AWS Secrets Manager / SSM Parameter Store".to_string(),
                })
                .collect();
            out.push(
                FindingDraft {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity: FindingSeverity::Critical,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: "Plaintext secret or credential pattern found in node metadata"
                        .to_string(),
                    rationale: "Embedding credentials in architecture YAML risks accidental leakage to Git, AI prompts, and exported diagrams.".to_string(),
                    evidence,
                    remediation: vec![RemediationStep {
                        step: "Remove plaintext credentials and reference AWS Secrets Manager or KMS-encrypted SSM parameters.".to_string(),
                        target_id: None,
                        iac_hint: Some("Use aws_secretsmanager_secret or manage_master_user_password = true".to_string()),
                    }],
                    confidence: Confidence::High,
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TlsInTransitRule;

impl WellArchitectedRule for TlsInTransitRule {
    fn id(&self) -> &'static str {
        "SEC-TLS-MISSING-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Public entry points should enforce TLS/HTTPS in transit",
            "ALB, CloudFront, and API Gateway entry points should enforce HTTPS/TLS 1.2+.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_public_entry(n))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_public_entry(n)) {
            if meta_bool(&n.metadata, &["tls_enabled", "https_only"]) == Some(false) {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!(
                            "Public entry point '{}' does not enforce HTTPS/TLS",
                            n.label
                        ),
                        rationale: "Serving unencrypted HTTP traffic exposes session tokens and payloads in transit.",
                        field: "metadata.https_only",
                        observed: "false".to_string(),
                        expected: "true (ACM TLS 1.2+)",
                        remediation_step: "Enable HTTPS listener with AWS Certificate Manager and redirect HTTP -> HTTPS.",
                        iac_hint: Some("viewer_protocol_policy = \"redirect-to-https\""),
                    }
                    .build(ctx.topology_fingerprint),
                );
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

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (page_id, n) in ctx.all_nodes.iter().filter(|(_, n)| is_rds_or_db(n)) {
            let cmap = ctx.container_maps.get(*page_id);
            let in_public =
                cmap.is_some_and(|m| container_ancestors_public(n.parent.as_deref(), m));
            let explicit_public = meta_bool(&n.metadata, &["publicly_accessible"]).unwrap_or(false);
            if in_public || explicit_public {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Critical,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!(
                            "Database '{}' is placed in a public subnet or publicly accessible",
                            n.label
                        ),
                        rationale: "Exposing databases directly to public subnets creates severe unauthorized access risk.",
                        field: "parent / metadata.publicly_accessible",
                        observed: format!(
                            "in_public_subnet={in_public}, publicly_accessible={explicit_public}"
                        ),
                        expected: "private_subnet and publicly_accessible=false",
                        remediation_step: "Move database into a private_subnet container and set publicly_accessible = false.",
                        iac_hint: Some("publicly_accessible = false; db_subnet_group_name = private subnets"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

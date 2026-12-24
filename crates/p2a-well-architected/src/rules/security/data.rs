//! Security rules for encryption at rest, KMS key rotation, secrets hygiene, and TLS in transit.

use p2a_security_core::Redactor;

use crate::autofix::{security_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_kms_key, is_public_entry, is_real_identifier, is_stateful_storage_or_db, meta_bool,
    meta_str, rule_def, FindingDraft, SingleElementFinding,
};
use crate::rules::{
    has_direct_kms_edge, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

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
            .any(|(_, n)| is_stateful_storage_or_db(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(security_fixes::fix_encryption_at_rest(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            for n in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_stateful_storage_or_db(n, ctx.catalog))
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
                    None => {
                        let has_kms_meta =
                            meta_str(&n.metadata, &["kms_key_id", "kms_key_arn"])
                                .is_some_and(is_real_identifier);
                        if has_kms_meta || has_direct_kms_edge(page, &n.id, ctx.catalog) {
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
                        );
                    }
                }
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct KmsKeyRotationRule;

impl WellArchitectedRule for KmsKeyRotationRule {
    fn id(&self) -> &'static str {
        "SEC-KMS-ROTATION-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Customer-managed KMS keys must enable automatic key rotation",
            "AWS KMS CMKs should set enable_key_rotation = true to rotate cryptographic backing keys annually.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_kms_key(n, ctx.catalog))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_kms_key(n, ctx.catalog))
        {
            let rot = meta_bool(
                &n.metadata,
                &[
                    "enable_key_rotation",
                    "key_rotation_enabled",
                    "rotation_enabled",
                ],
            );
            if rot == Some(true) {
                continue;
            }
            let (status, severity, conf, obs, msg) = if rot == Some(false) {
                (
                    FindingStatus::Open,
                    FindingSeverity::Medium,
                    Confidence::High,
                    "false",
                    "disables automatic key rotation",
                )
            } else {
                (
                    FindingStatus::Unknown,
                    FindingSeverity::Unknown,
                    Confidence::Low,
                    "<missing>",
                    "rotation posture is unknown",
                )
            };
            out.push(
                SingleElementFinding {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity,
                    status,
                    confidence: conf,
                    element_id: &n.id,
                    title: format!("KMS key '{}' {msg}", n.label),
                    rationale: "Disabling annual KMS key rotation increases blast radius if backing key material is exposed.",
                    field: "metadata.enable_key_rotation",
                    observed: obs.to_string(),
                    expected: "enable_key_rotation=true",
                    remediation_step: "Set enable_key_rotation = true on the customer-managed KMS key.",
                    iac_hint: Some("enable_key_rotation = true"),
                }
                .build(ctx.topology_fingerprint),
            );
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
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_public_entry(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(security_fixes::fix_tls_in_transit(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_public_entry(n, ctx.catalog))
        {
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

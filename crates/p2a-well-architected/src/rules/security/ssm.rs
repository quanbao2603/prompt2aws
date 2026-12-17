//! SSM Parameter SecureString KMS (`SEC-SSM-SECURESTRING-KMS-001`) and runtime decrypt (`SEC-SSM-RUNTIME-DECRYPT-001`) rules.

use std::collections::BTreeMap;

use p2a_schema::Node;
use serde_json::Value;

use crate::autofix::{iam_ssm_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    doc_policy_bool, is_compute_caller, is_real_identifier, is_ssm_parameter, meta_bool, meta_str,
    rule_def, SingleElementFinding,
};
use crate::rules::{
    has_direct_kms_edge, AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext,
    WellArchitectedRule,
};

fn ssm_param_type(node: &Node) -> Option<&str> {
    meta_str(&node.metadata, &["parameter_type", "type", "ssm_type"])
}

fn ssm_is_sensitive(node: &Node) -> bool {
    if meta_bool(
        &node.metadata,
        &["sensitive", "contains_secret", "is_secret"],
    )
    .unwrap_or(false)
    {
        return true;
    }
    let name_or_label = format!(
        "{} {} {}",
        node.label,
        node.subtitle.as_deref().unwrap_or_default(),
        meta_str(&node.metadata, &["parameter_name", "name"]).unwrap_or_default()
    )
    .to_ascii_lowercase();
    [
        "secret",
        "password",
        "token",
        "api_key",
        "apikey",
        "private_key",
        "credential",
    ]
    .iter()
    .any(|kw| name_or_label.contains(kw))
}

fn ssm_requires_cmk(node: &Node, ctx: &RuleEvalContext<'_>) -> bool {
    meta_bool(&node.metadata, &["require_cmk", "cmk_required"])
        .or_else(|| doc_policy_bool(ctx.canonical, &["require_cmk", "require_cmk_for_ssm"]))
        .unwrap_or(false)
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SsmSecureStringKmsRule;

impl WellArchitectedRule for SsmSecureStringKmsRule {
    fn id(&self) -> &'static str {
        "SEC-SSM-SECURESTRING-KMS-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "SSM SecureString parameters are KMS-encrypted (CMK checked only when policy requires)",
            "SSM SecureString uses AWS-managed KMS encryption (alias/aws/ssm) by default even without key_id; customer-managed KMS keys are enforced only when policy requires CMK.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_ssm_parameter(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node
            .is_some_and(|n| iam_ssm_fixes::can_fix_ssm_securestring(ctx.doc, ctx.finding, n))
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(iam_ssm_fixes::fix_ssm_securestring_kms(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            for n in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_ssm_parameter(n, ctx.catalog))
            {
                let has_kms_edge = has_direct_kms_edge(page, &n.id, ctx.catalog);
                let Some(ptype) = ssm_param_type(n) else {
                    let has_kms_key = meta_str(&n.metadata, &["key_id", "kms_key_id"])
                        .is_some_and(is_real_identifier);
                    if has_kms_edge || has_kms_key {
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
                            title: format!("SSM parameter '{}' type is unspecified", n.label),
                            rationale: "Cannot verify whether parameter stores secrets as SecureString without metadata.parameter_type.",
                            field: "metadata.parameter_type",
                            observed: "<missing>".to_string(),
                            expected: "SecureString (or explicit String/StringList classification)",
                            remediation_step: "Record parameter_type (SecureString | String | StringList) in metadata.",
                            iac_hint: Some("type = \"SecureString\" on aws_ssm_parameter"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                    continue;
                };

                if ptype.eq_ignore_ascii_case("SecureString") {
                    let key_id = meta_str(&n.metadata, &["key_id", "kms_key_id"])
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let uses_default_kms = key_id.is_none()
                        || key_id.is_some_and(|k| k.eq_ignore_ascii_case("alias/aws/ssm"));
                    if uses_default_kms && !has_kms_edge && ssm_requires_cmk(n, ctx) {
                        out.push(
                            SingleElementFinding {
                                rule_id: self.id(),
                                pillar: self.pillar(),
                                severity: FindingSeverity::Medium,
                                status: FindingStatus::Open,
                                confidence: Confidence::High,
                                element_id: &n.id,
                                title: format!(
                                    "SecureString parameter '{}' uses default AWS KMS key (alias/aws/ssm) but policy requires CMK",
                                    n.label
                                ),
                                rationale: "SecureString is KMS-encrypted by default via alias/aws/ssm, but active policy requires a customer-managed KMS key (CMK) for key rotation/access control.",
                                field: "metadata.key_id",
                                observed: key_id.unwrap_or("alias/aws/ssm (default)").to_string(),
                                expected: "Customer Managed Key (CMK) ARN/ID",
                                remediation_step: "Configure an existing customer-managed KMS key (key_id) and grant caller kms:Decrypt.",
                                iac_hint: Some("key_id = var.ssm_kms_key_id"),
                            }
                            .build(ctx.topology_fingerprint),
                        );
                    }
                } else if ssm_is_sensitive(n) {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &n.id,
                            title: format!(
                                "Sensitive SSM parameter '{}' uses plaintext type '{}'",
                                n.label, ptype
                            ),
                            rationale: "Sensitive configuration/secrets stored in SSM Parameter Store must use SecureString KMS encryption rather than plaintext String/StringList.",
                            field: "metadata.parameter_type",
                            observed: ptype.to_string(),
                            expected: "SecureString",
                            remediation_step: "Use SecureString parameter type (Terraform aws_ssm_parameter or out-of-band provisioning; CFN AWS::SSM::Parameter does not create SecureString).",
                            iac_hint: Some("type = \"SecureString\""),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
            }
        }
    }
}

fn caller_with_decryption(node: &Node) -> Option<bool> {
    if let Some(b) = meta_bool(
        &node.metadata,
        &[
            "with_decryption",
            "get_parameter_with_decryption",
            "ssm_with_decryption",
        ],
    ) {
        return Some(b);
    }
    node.metadata
        .get("ssm_call_options")
        .and_then(Value::as_object)
        .and_then(|m| {
            m.get("with_decryption")
                .or_else(|| m.get("WithDecryption"))
                .and_then(Value::as_bool)
        })
}

fn find_ssm_decrypt_targets<'a>(ctx: &'a RuleEvalContext<'a>) -> Vec<(&'a Node, Option<&'a Node>)> {
    let mut pairs = Vec::new();
    for page in &ctx.canonical.pages {
        let nodes_by_id: BTreeMap<&str, &Node> = page
            .topology
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n))
            .collect();
        let mut seen_callers = std::collections::BTreeSet::new();
        for edge in &page.topology.edges {
            let (Some(src), Some(dst)) = (
                nodes_by_id.get(edge.from.as_str()),
                nodes_by_id.get(edge.to.as_str()),
            ) else {
                continue;
            };
            if is_compute_caller(src, ctx.catalog) && is_ssm_parameter(dst, ctx.catalog) {
                let ptype = ssm_param_type(dst);
                let needs_decrypt = ptype.is_none()
                    || ptype.is_some_and(|t| t.eq_ignore_ascii_case("SecureString"));
                if needs_decrypt {
                    seen_callers.insert(src.id.as_str());
                    pairs.push((*src, Some(*dst)));
                }
            }
        }
        for n in &page.topology.nodes {
            if !seen_callers.contains(n.id.as_str())
                && is_compute_caller(n, ctx.catalog)
                && (caller_with_decryption(n).is_some()
                    || meta_bool(&n.metadata, &["reads_ssm_secure_string"]).unwrap_or(false))
            {
                pairs.push((n, None));
            }
        }
    }
    pairs
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SsmRuntimeDecryptRule;

impl WellArchitectedRule for SsmRuntimeDecryptRule {
    fn id(&self) -> &'static str {
        "SEC-SSM-RUNTIME-DECRYPT-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "SSM GetParameter calls on SecureString must pass runtime WithDecryption=true",
            "WithDecryption=true is an AWS SDK GetParameter runtime call option, not an IAM policy field; missing SDK call evidence yields Unknown and requires manual code remediation.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        !find_ssm_decrypt_targets(ctx).is_empty()
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (caller, target_opt) in find_ssm_decrypt_targets(ctx) {
            let target_label = target_opt
                .map(|t| t.label.as_str())
                .unwrap_or("SSM SecureString");
            match caller_with_decryption(caller) {
                Some(true) => {}
                Some(false) => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &caller.id,
                        title: format!(
                            "Compute workload '{}' calls GetParameter on '{}' with WithDecryption=false",
                            caller.label, target_label
                        ),
                        rationale: "WithDecryption=true is an ssm:GetParameter SDK runtime call option (not an IAM policy field); omitting or disabling it returns encrypted ciphertext.",
                        field: "metadata.with_decryption",
                        observed: "false".to_string(),
                        expected: "WithDecryption=true on GetParameter runtime call",
                        remediation_step: "Manual code update required: pass WithDecryption=true in the application's ssm:GetParameter call (do not modify IAM policies for WithDecryption).",
                        iac_hint: None,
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
                        element_id: &caller.id,
                        title: format!(
                            "Runtime GetParameter WithDecryption posture for '{}' reading '{}' is unknown",
                            caller.label, target_label
                        ),
                        rationale: "WithDecryption=true is a runtime GetParameter API call option, not an IAM field; topology alone lacks SDK call evidence.",
                        field: "metadata.with_decryption",
                        observed: "<missing call evidence>".to_string(),
                        expected: "WithDecryption=true verified in application code",
                        remediation_step: "Verify application code passes WithDecryption=true to GetParameter (manual check; never alter IAM for WithDecryption).",
                        iac_hint: None,
                    }
                    .build(ctx.topology_fingerprint),
                ),
            }
        }
    }
}

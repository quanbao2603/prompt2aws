//! Open/Closed rule registry for AWS Well-Architected & Security/Cost Guardrails.

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};
use sha2::{Digest, Sha256};

use crate::autofix::{AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    ArchitectureFinding, ArchitectureReviewReport, Confidence, FindingSeverity, FindingStatus,
    PolicyWaiver, ReviewOptions, ReviewSummary, RuleDefinition,
};
use crate::rules::cost::{
    BedrockTokenBudgetRule, BudgetExceededRule, IdleResourceRule, NatGatewayCountRule,
    UnknownPricingRule,
};
use crate::rules::helpers::make_finding_id;
use crate::rules::operational_excellence::{
    AuditLoggingMissingRule, BedrockInvocationLoggingRule, LogRetentionPolicyRule,
};
use crate::rules::performance::{
    DynamoDbPitrRule, EdgeWafAttachmentRule, GravitonRightSizingRule, KmsKeyRotationRule,
    S3LifecyclePolicyRule, SyncBottleneckRule, VpcGatewayEndpointRule,
};
use crate::rules::reliability::{
    ApiGatewayThrottlingRule, DatabaseBackupRetentionRule, EcsMultiAzRule, EksMultiAzRule,
    EventBridgeDeliveryRule, LambdaFailureHandlingRule, MultiAzDatabaseRule,
    SingleAzNatGatewayRule, SingleInstanceComputeRule,
};
use crate::rules::security::{
    ApiGatewayAuthRule, BedrockGuardrailsRule, CloudFrontOacRule, CloudFrontWafRule,
    EncryptionAtRestRule, IamWildcardRule, PublicDatabaseRule, S3PublicAccessRule,
    SecretsExposureRule, SecurityGroupPublicIngressRule, SsmRuntimeDecryptRule,
    SsmSecureStringKmsRule, TlsInTransitRule,
};
use crate::rules::sustainability::DataTransferEdgeCachingRule;
use crate::rules::{
    baseline_catalog, AutoFixEligibilityContext, RuleEvalContext, WellArchitectedRule,
    ENGINE_VERSION, RULESET_VERSION,
};

/// Extensible Open/Closed registry of `WellArchitectedRule` implementations.
///
/// Adding a new rule requires implementing `WellArchitectedRule` on one struct and registering it
/// here (or via `register` / `with_rule`) with zero modifications to the core evaluator.
pub struct RuleRegistry {
    rules: Vec<Box<dyn WellArchitectedRule>>,
}

impl std::fmt::Debug for RuleRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<&str> = self.rules.iter().map(|r| r.id()).collect();
        f.debug_struct("RuleRegistry").field("rules", &ids).finish()
    }
}

impl Default for RuleRegistry {
    fn default() -> Self {
        Self::default_aws_rules()
    }
}

impl RuleRegistry {
    /// Creates an empty rule registry for custom or scoped rule suites.
    pub fn new() -> Self {
        Self { rules: Vec::new() }
    }

    /// Registers a single rule in deterministic evaluation order.
    pub fn register(&mut self, rule: impl WellArchitectedRule + 'static) {
        self.rules.push(Box::new(rule));
    }

    /// Builder-style helper to register a rule and return `self`.
    pub fn with_rule(mut self, rule: impl WellArchitectedRule + 'static) -> Self {
        self.register(rule);
        self
    }

    /// Returns the default AWS Well-Architected 6-pillar & Guardrail ruleset (38 rules).
    pub fn default_aws_rules() -> Self {
        Self::new()
            .with_rule(S3PublicAccessRule)
            .with_rule(IamWildcardRule)
            .with_rule(SecurityGroupPublicIngressRule)
            .with_rule(EncryptionAtRestRule)
            .with_rule(SecretsExposureRule)
            .with_rule(TlsInTransitRule)
            .with_rule(PublicDatabaseRule)
            .with_rule(SsmSecureStringKmsRule)
            .with_rule(SsmRuntimeDecryptRule)
            .with_rule(BedrockGuardrailsRule)
            .with_rule(ApiGatewayAuthRule)
            .with_rule(CloudFrontOacRule)
            .with_rule(CloudFrontWafRule)
            .with_rule(EdgeWafAttachmentRule)
            .with_rule(KmsKeyRotationRule)
            .with_rule(MultiAzDatabaseRule)
            .with_rule(DatabaseBackupRetentionRule)
            .with_rule(DynamoDbPitrRule)
            .with_rule(SingleAzNatGatewayRule)
            .with_rule(SingleInstanceComputeRule)
            .with_rule(LambdaFailureHandlingRule)
            .with_rule(EventBridgeDeliveryRule)
            .with_rule(ApiGatewayThrottlingRule)
            .with_rule(EcsMultiAzRule)
            .with_rule(EksMultiAzRule)
            .with_rule(NatGatewayCountRule)
            .with_rule(IdleResourceRule)
            .with_rule(BudgetExceededRule)
            .with_rule(UnknownPricingRule)
            .with_rule(BedrockTokenBudgetRule)
            .with_rule(AuditLoggingMissingRule)
            .with_rule(LogRetentionPolicyRule)
            .with_rule(BedrockInvocationLoggingRule)
            .with_rule(SyncBottleneckRule)
            .with_rule(VpcGatewayEndpointRule)
            .with_rule(GravitonRightSizingRule)
            .with_rule(S3LifecyclePolicyRule)
            .with_rule(DataTransferEdgeCachingRule)
    }

    /// Returns the registered rule trait objects in catalog order.
    pub fn rules(&self) -> &[Box<dyn WellArchitectedRule>] {
        &self.rules
    }

    /// Returns the deterministic versioned catalog of all registered rules.
    pub fn catalog(&self) -> Vec<RuleDefinition> {
        self.rules.iter().map(|r| r.definition()).collect()
    }

    /// Deterministic SHA-256 hash of the registered rule catalog for artifact provenance.
    pub fn ruleset_hash(&self) -> String {
        let catalog = self.catalog();
        let payload = serde_json::to_string(&catalog).unwrap_or_default();
        let mut hasher = Sha256::new();
        hasher.update(RULESET_VERSION.as_bytes());
        hasher.update(b":");
        hasher.update(payload.as_bytes());
        format!("sha256:{}", hex::encode(hasher.finalize()))
    }

    /// Returns `true` if any registered rule for `rule_id` supports deterministic Auto-Fix (`S3-3`).
    pub fn is_autofix_supported(&self, rule_id: &str) -> bool {
        self.rules
            .iter()
            .any(|r| r.id() == rule_id && r.supports_autofix())
    }

    /// Evaluates whether a finding is eligible for non-fabricating Auto-Fix via its registered rule.
    pub fn is_finding_autofix_available(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        if !matches!(
            ctx.finding.status,
            FindingStatus::Open | FindingStatus::Unknown
        ) {
            return false;
        }
        self.rules
            .iter()
            .find(|r| r.id() == ctx.finding.rule_id)
            .is_some_and(|r| r.can_autofix(ctx))
    }

    /// Evaluates every registered rule deterministically on `doc` using the embedded baseline catalog.
    pub fn evaluate(
        &self,
        doc: &ArchitectureDocument,
        options: &ReviewOptions,
    ) -> Result<ArchitectureReviewReport, WellArchitectedError> {
        let catalog = baseline_catalog()?;
        self.evaluate_with_catalog(doc, options, catalog)
    }

    /// Evaluates every registered rule deterministically on `doc` using `catalog` (`S3-1`).
    pub fn evaluate_with_catalog(
        &self,
        doc: &ArchitectureDocument,
        options: &ReviewOptions,
        catalog: &CatalogRegistry,
    ) -> Result<ArchitectureReviewReport, WellArchitectedError> {
        let canonical = canonicalize_document(doc);
        let topo_fp = fingerprint_topology(&canonical).map_err(|e| {
            WellArchitectedError::FingerprintFailed {
                reason: e.to_string(),
            }
        })?;
        let rhash = self.ruleset_hash();
        let ctx = RuleEvalContext::with_catalog(&canonical, options, &topo_fp, catalog);

        let mut findings: Vec<ArchitectureFinding> = Vec::new();
        let mut triggered_rules: BTreeSet<&'static str> = BTreeSet::new();
        for rule in &self.rules {
            let before = findings.len();
            rule.evaluate(&ctx, &mut findings);
            if findings.len() > before || rule.is_applicable(&ctx) {
                triggered_rules.insert(rule.id());
            }
        }

        if options.include_not_applicable {
            append_not_applicable(
                &self.rules,
                &triggered_rules,
                &canonical.meta.id,
                &topo_fp,
                &mut findings,
            );
        }

        let expired_waivers_count = apply_waivers(&mut findings, options);
        for f in &mut findings {
            let target_node = f.affected_ids.first().and_then(|target_id| {
                canonical
                    .pages
                    .iter()
                    .flat_map(|p| p.topology.nodes.iter())
                    .find(|n| &n.id == target_id)
            });
            let elig_ctx = AutoFixEligibilityContext {
                doc: &canonical,
                finding: f,
                target_node,
                catalog,
            };
            f.autofix_available = self.is_finding_autofix_available(&elig_ctx);
        }
        findings.sort_by(|a, b| {
            a.severity
                .cmp(&b.severity)
                .then_with(|| a.rule_id.cmp(&b.rule_id))
                .then_with(|| a.finding_id.cmp(&b.finding_id))
        });

        let guardrail_ids: BTreeSet<String> = self
            .catalog()
            .into_iter()
            .filter(|r| r.guardrail)
            .map(|r| r.rule_id)
            .collect();
        let summary = build_summary(&findings, &guardrail_ids, expired_waivers_count);
        let guardrail_passed = if options.strict_guardrails {
            summary.blocking_guardrails == 0
        } else {
            !findings.iter().any(|f| {
                matches!(f.status, FindingStatus::Open)
                    && matches!(f.severity, FindingSeverity::Critical)
            })
        };

        Ok(ArchitectureReviewReport {
            engine_version: ENGINE_VERSION.to_string(),
            ruleset_version: RULESET_VERSION.to_string(),
            ruleset_hash: rhash,
            document_id: canonical.meta.id,
            document_revision: canonical.document_revision,
            topology_fingerprint: topo_fp,
            strict_guardrails: options.strict_guardrails,
            guardrail_passed,
            summary,
            findings,
        })
    }

    /// Dispatches Auto-Fix proposal generation to the registered [`WellArchitectedRule`] (`S3-3`).
    pub fn propose_autofix(
        &self,
        doc: &ArchitectureDocument,
        finding_id: &str,
        options: &ReviewOptions,
    ) -> Result<AutoFixPlan, WellArchitectedError> {
        let catalog = baseline_catalog()?;
        self.propose_autofix_with_catalog(doc, finding_id, options, catalog)
    }

    /// Dispatches Auto-Fix proposal generation with an injected [`CatalogRegistry`] (`S3-1` + `S3-3`).
    pub fn propose_autofix_with_catalog(
        &self,
        doc: &ArchitectureDocument,
        finding_id: &str,
        options: &ReviewOptions,
        catalog: &CatalogRegistry,
    ) -> Result<AutoFixPlan, WellArchitectedError> {
        if finding_id.trim().is_empty() {
            return Err(WellArchitectedError::InvalidInput {
                reason: "finding_id must not be empty".to_string(),
            });
        }

        let report = self.evaluate_with_catalog(doc, options, catalog)?;
        let finding = report
            .findings
            .iter()
            .find(|f| f.finding_id == finding_id)
            .ok_or_else(|| WellArchitectedError::InvalidInput {
                reason: format!("finding '{finding_id}' not found in architecture review"),
            })?;

        let rule = self
            .rules
            .iter()
            .find(|r| r.id() == finding.rule_id)
            .filter(|r| r.supports_autofix())
            .ok_or_else(|| WellArchitectedError::InvalidInput {
                reason: format!(
                    "rule '{}' does not support deterministic autofix",
                    finding.rule_id
                ),
            })?;

        if !matches!(finding.status, FindingStatus::Open | FindingStatus::Unknown) {
            return Err(WellArchitectedError::InvalidInput {
                reason: format!(
                    "finding '{finding_id}' has status '{}' and is not eligible for autofix",
                    finding.status.as_str()
                ),
            });
        }

        let canonical = canonicalize_document(doc);
        let ctx = AutoFixContext {
            doc: &canonical,
            finding,
            topo_fp: &report.topology_fingerprint,
            catalog,
        };
        rule.autofix(&ctx).unwrap_or_else(|| {
            Err(WellArchitectedError::InvalidInput {
                reason: format!(
                    "rule '{}' does not support deterministic autofix",
                    finding.rule_id
                ),
            })
        })
    }
}

fn append_not_applicable(
    rules: &[Box<dyn WellArchitectedRule>],
    triggered_rules: &BTreeSet<&'static str>,
    doc_id: &str,
    topo_fp: &str,
    findings: &mut Vec<ArchitectureFinding>,
) {
    for rule in rules {
        if triggered_rules.contains(rule.id()) {
            continue;
        }
        let def = rule.definition();
        let affected = vec![doc_id.to_string()];
        findings.push(ArchitectureFinding {
            finding_id: make_finding_id(&def.rule_id, &affected),
            rule_id: def.rule_id,
            pillar: def.pillar,
            severity: FindingSeverity::Info,
            status: FindingStatus::NotApplicable,
            affected_ids: affected,
            title: def.title,
            rationale: "Rule did not match applicable resources in this architecture.".to_string(),
            evidence: Vec::new(),
            remediation: Vec::new(),
            confidence: Confidence::High,
            source_fingerprint: topo_fp.to_string(),
            rule_version: def.version,
            active_waiver_id: None,
            waiver_note: None,
            autofix_available: false,
        });
    }
}

fn apply_waivers(findings: &mut [ArchitectureFinding], options: &ReviewOptions) -> usize {
    let mut expired_waivers_count = 0usize;
    let waiver_map: BTreeMap<&str, &PolicyWaiver> = options
        .waivers
        .iter()
        .map(|w| (w.finding_id.as_str(), w))
        .collect();
    for f in findings {
        if let Some(w) = waiver_map.get(f.finding_id.as_str()) {
            if options.now_epoch_secs <= w.expires_at_epoch_secs {
                f.status = FindingStatus::Waived;
                f.active_waiver_id = Some(w.waiver_id.clone());
                f.waiver_note = Some(format!(
                    "Waived by {} (owner: {}, reason: {}) until {}",
                    w.approved_by, w.owner, w.reason, w.expires_at_epoch_secs
                ));
            } else {
                expired_waivers_count += 1;
                if matches!(
                    f.status,
                    FindingStatus::Waived | FindingStatus::Acknowledged
                ) {
                    f.status = FindingStatus::Open;
                }
                f.active_waiver_id = None;
                f.waiver_note = Some(format!(
                    "Waiver '{}' expired at {}; finding returned to {}",
                    w.waiver_id,
                    w.expires_at_epoch_secs,
                    f.status.as_str()
                ));
            }
        }
    }
    expired_waivers_count
}

fn build_summary(
    findings: &[ArchitectureFinding],
    guardrail_ids: &BTreeSet<String>,
    expired_waivers_count: usize,
) -> ReviewSummary {
    let mut summary = ReviewSummary {
        total_findings: findings.len(),
        expired_waivers_count,
        ..Default::default()
    };
    for f in findings {
        match f.status {
            FindingStatus::Open => summary.open_count += 1,
            FindingStatus::Unknown => summary.unknown_count += 1,
            FindingStatus::Waived => summary.waived_count += 1,
            FindingStatus::NotApplicable => summary.not_applicable_count += 1,
            FindingStatus::Acknowledged | FindingStatus::Resolved => {}
        }
        *summary
            .by_severity
            .entry(f.severity.as_str().to_string())
            .or_insert(0) += 1;
        *summary
            .by_pillar
            .entry(f.pillar.as_str().to_string())
            .or_insert(0) += 1;

        if guardrail_ids.contains(&f.rule_id)
            && matches!(f.status, FindingStatus::Open)
            && matches!(
                f.severity,
                FindingSeverity::Critical | FindingSeverity::High
            )
        {
            summary.blocking_guardrails += 1;
        }
    }
    summary
}

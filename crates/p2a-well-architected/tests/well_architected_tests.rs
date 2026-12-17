//! Unit & golden tests for `p2a-well-architected` (ECA-1 & ECA-2 DoD).

use p2a_schema::parse_yaml;
use p2a_well_architected::{
    builtin_rule_catalog, evaluate_guardrails, render_review_markdown, review_architecture,
    ruleset_hash, FindingSeverity, FindingStatus, PolicyWaiver, ReviewOptions,
};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn review_is_deterministic_covers_18_rules_and_treats_missing_metadata_as_unknown() {
    assert!(builtin_rule_catalog().len() >= 18);
    let h1 = ruleset_hash();
    let h2 = ruleset_hash();
    assert_eq!(h1, h2);
    assert!(h1.starts_with("sha256:"));

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let opts = ReviewOptions {
        now_epoch_secs: 1_700_000_000,
        monthly_budget_usd: Some(100.0),
        estimated_monthly_usd: Some(580.0),
        unpriced_node_ids: vec!["custom_node".to_string()],
        include_not_applicable: true,
        ..Default::default()
    };

    let rep1 = review_architecture(&doc, &opts)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let rep2 = review_architecture(&doc, &opts)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        serde_json::to_string(&rep1).ok(),
        serde_json::to_string(&rep2).ok(),
        "review report must be byte-for-byte deterministic"
    );

    // Budget breach + unknown pricing must both be reported honestly
    assert!(rep1
        .findings
        .iter()
        .any(|f| f.rule_id == "COST-BUDGET-EXCEEDED-001" && f.status == FindingStatus::Open));
    assert!(rep1
        .findings
        .iter()
        .any(|f| f.rule_id == "COST-UNKNOWN-PRICING-001" && f.status == FindingStatus::Unknown));
    // Missing S3/encryption metadata must produce `Unknown`, NEVER silently pass
    assert!(rep1.summary.unknown_count > 0);
    assert!(rep1.summary.not_applicable_count > 0);

    let md = render_review_markdown(&rep1);
    assert!(md.contains("COST-BUDGET-EXCEEDED-001"));
    assert!(md.contains(&rep1.ruleset_hash));
}

#[test]
fn waiver_active_waives_finding_and_expired_waiver_reverts_to_open_without_deletion() {
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let base = review_architecture(
        &doc,
        &ReviewOptions {
            now_epoch_secs: 1_700_000_000,
            monthly_budget_usd: Some(50.0),
            estimated_monthly_usd: Some(580.0),
            ..Default::default()
        },
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    let budget_finding = base
        .findings
        .iter()
        .find(|f| f.rule_id == "COST-BUDGET-EXCEEDED-001")
        .unwrap_or_else(|| unreachable!());
    let waiver = PolicyWaiver {
        waiver_id: "wvr-budget-1".to_string(),
        finding_id: budget_finding.finding_id.clone(),
        reason: "Temporary peak season allowance".to_string(),
        owner: "finops-lead".to_string(),
        created_at_epoch_secs: 1_700_000_000,
        expires_at_epoch_secs: 1_700_086_400,
        approved_by: "cto".to_string(),
        source_revision: doc.document_revision,
    };

    // Before expiry: status is Waived and finding is preserved
    let active = review_architecture(
        &doc,
        &ReviewOptions {
            now_epoch_secs: 1_700_010_000,
            monthly_budget_usd: Some(50.0),
            estimated_monthly_usd: Some(580.0),
            waivers: vec![waiver.clone()],
            ..Default::default()
        },
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let f_active = active
        .findings
        .iter()
        .find(|f| f.finding_id == budget_finding.finding_id)
        .unwrap_or_else(|| unreachable!());
    assert_eq!(f_active.status, FindingStatus::Waived);
    assert_eq!(f_active.active_waiver_id.as_deref(), Some("wvr-budget-1"));

    // After expiry: status reverts to Open (never deleted!) and expired_waivers_count == 1
    let expired = review_architecture(
        &doc,
        &ReviewOptions {
            now_epoch_secs: 1_700_100_000,
            monthly_budget_usd: Some(50.0),
            estimated_monthly_usd: Some(580.0),
            waivers: vec![waiver],
            ..Default::default()
        },
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let f_expired = expired
        .findings
        .iter()
        .find(|f| f.finding_id == budget_finding.finding_id)
        .unwrap_or_else(|| unreachable!());
    assert_eq!(f_expired.status, FindingStatus::Open);
    assert_eq!(expired.summary.expired_waivers_count, 1);
}

#[test]
fn strict_guardrails_block_plaintext_secrets_public_db_and_public_s3() {
    let risky_yaml = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: "risky_stack"
  title: "Risky Stack"
  default_region: "us-east-1"
direction: "LR"
topology:
  containers:
    - id: "pub_sub"
      kind: "public_subnet"
      label: "Public Subnet"
  nodes:
    - id: "db_prod"
      kind: "database"
      label: "Prod RDS AKIAIOSFODNN7EXAMPLE"
      parent: "pub_sub"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:database:amazon-rds"
        kind: "service"
        slug: "amazon-rds"
      metadata:
        storage_encrypted: false
        multi_az: false
        backup_retention_period: 1
    - id: "bucket_raw"
      label: "Public Bucket"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:storage:amazon-simple-storage-service"
        kind: "service"
        slug: "amazon-simple-storage-service"
      metadata:
        public_access_block: false
        encrypted: false
"#;
    let doc = parse_yaml(risky_yaml)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let rep = evaluate_guardrails(&doc, ReviewOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert!(!rep.guardrail_passed);
    assert!(rep.summary.blocking_guardrails >= 4);
    assert!(rep.findings.iter().any(
        |f| f.rule_id == "SEC-SECRETS-EXPOSURE-001" && f.severity == FindingSeverity::Critical
    ));
    assert!(
        rep.findings
            .iter()
            .any(|f| f.rule_id == "SEC-PUBLIC-DATABASE-001"
                && f.severity == FindingSeverity::Critical)
    );
    assert!(rep
        .findings
        .iter()
        .any(|f| f.rule_id == "SEC-S3-PUBLIC-001" && f.status == FindingStatus::Open));
    assert!(rep
        .findings
        .iter()
        .any(|f| f.rule_id == "REL-MULTI-AZ-MISSING-001" && f.status == FindingStatus::Open));
}

#[test]
fn well_architected_error_exposes_stable_codes_and_non_retryable_classification() {
    use p2a_well_architected::{well_architected_error_codes, WellArchitectedError};

    let cases = [
        (
            WellArchitectedError::InvalidInput {
                reason: "missing page".to_string(),
            },
            well_architected_error_codes::INVALID_INPUT,
        ),
        (
            WellArchitectedError::FingerprintFailed {
                reason: "serialization failed".to_string(),
            },
            well_architected_error_codes::FINGERPRINT_FAILED,
        ),
        (
            WellArchitectedError::RuleEvaluationFailed {
                rule_id: "SEC-S3-PUBLIC-001".to_string(),
                reason: "invalid state".to_string(),
            },
            well_architected_error_codes::RULE_EVALUATION_FAILED,
        ),
        (
            WellArchitectedError::InvalidWaiver {
                waiver_id: "wvr-1".to_string(),
                reason: "missing owner".to_string(),
            },
            well_architected_error_codes::INVALID_WAIVER,
        ),
    ];

    for (err, expected_code) in cases {
        assert_eq!(err.code(), expected_code);
        assert!(!err.is_retryable());
        assert!(err.to_string().contains(expected_code));
    }
}

#[test]
fn rule_registry_supports_ocp_custom_rule_registration_without_modifying_evaluator() {
    use p2a_well_architected::{
        make_finding_id, Confidence, FindingEvidence, FindingSource, Pillar, ReviewFinding,
        RuleEvalContext, RuleRegistry, WellArchitectedRule,
    };

    struct CustomTaggingRule;

    impl WellArchitectedRule for CustomTaggingRule {
        fn id(&self) -> &'static str {
            "OPS-CUSTOM-TAG-001"
        }

        fn pillar(&self) -> Pillar {
            Pillar::OperationalExcellence
        }

        fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
            let affected = vec![ctx.canonical.meta.id.clone()];
            out.push(ReviewFinding {
                finding_id: make_finding_id(self.id(), &affected),
                rule_id: self.id().to_string(),
                pillar: self.pillar(),
                severity: FindingSeverity::Low,
                status: FindingStatus::Open,
                affected_ids: affected,
                title: "Custom OCP tagging policy check".to_string(),
                rationale: "Demonstrates adding a rule without editing evaluator code.".to_string(),
                evidence: vec![FindingEvidence {
                    element_id: ctx.canonical.meta.id.clone(),
                    field: "meta.tags".to_string(),
                    observed: "custom".to_string(),
                    expected: "owner tag".to_string(),
                }],
                remediation: Vec::new(),
                confidence: Confidence::High,
                source_fingerprint: ctx.topology_fingerprint.to_string(),
                rule_version: "1.0".to_string(),
                active_waiver_id: None,
                waiver_note: None,
                autofix_available: false,
                source: FindingSource::DesignTimeRule,
                rule_default_severity: None,
                authority: None,
            });
        }
    }

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let base_count = RuleRegistry::default_aws_rules().rules().len();
    assert_eq!(base_count, 38);
    let registry = RuleRegistry::default_aws_rules().with_rule(CustomTaggingRule);
    assert_eq!(registry.rules().len(), base_count + 1);

    let report = registry
        .evaluate(&doc, &ReviewOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(report
        .findings
        .iter()
        .any(|f| f.rule_id == "OPS-CUSTOM-TAG-001" && f.status == FindingStatus::Open));
}

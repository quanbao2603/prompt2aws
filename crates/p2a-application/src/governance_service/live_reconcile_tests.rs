#![cfg(test)]

use super::*;
use crate::pricing_service::{
    BudgetEstimateEvaluation, BudgetEvaluationStatus, EstimateCoverage, EstimateStatus,
    PricingReport,
};
use p2a_ports::{LiveGovernanceFinding, LiveGovernanceSource};
use p2a_schema::{parse_yaml, AwsRefSource, AwsResourceRef};

fn empty_bundle(review: ArchitectureReviewReport) -> ArchitectureReviewBundle {
    ArchitectureReviewBundle {
        review,
        pricing: PricingReport {
            engine_version: "test".to_string(),
            price_source: "test".to_string(),
            effective_date: "test".to_string(),
            ttl_days: 0,
            price_table_hash: "test".to_string(),
            confidence: "test".to_string(),
            currency: "USD".to_string(),
            region: "us-east-1".to_string(),
            document_id: "doc".to_string(),
            document_revision: 1,
            topology_fingerprint: "fp".to_string(),
            line_items: Vec::new(),
            totals_by_container: Default::default(),
            total_monthly_usd_min: 0.0,
            total_monthly_usd_est: 0.0,
            total_monthly_usd_max: 0.0,
            unpriced_node_ids: Vec::new(),
            unknown_sku_node_ids: Vec::new(),
        },
        budget_evaluation: BudgetEstimateEvaluation {
            effective_monthly_budget_usd: None,
            estimated_monthly_usd: Some(0.0),
            estimate_status: EstimateStatus::Complete,
            budget_evaluation: BudgetEvaluationStatus::Unavailable,
            monthly_budget_estimate_enforced: false,
            monthly_budget_enforced: false,
            monthly_budget_advisory_mode: "advisory_only".to_string(),
            coverage: EstimateCoverage {
                estimate_status: EstimateStatus::Complete,
                priced_node_count: 0,
                unpriced_node_count: 0,
                unknown_sku_node_count: 0,
                missing_node_ids: Vec::new(),
                price_source: "test".to_string(),
            },
        },
        markdown_report: String::new(),
    }
}

fn finding(resource_id: &str) -> LiveGovernanceFinding {
    LiveGovernanceFinding {
        source: LiveGovernanceSource::AwsConfig,
        finding_id: "config:finding".to_string(),
        control_id: None,
        config_rule_id: Some("s3-bucket-public-read-prohibited".to_string()),
        title: "Config finding".to_string(),
        description: "AWS reported a non-compliant resource".to_string(),
        severity: "HIGH".to_string(),
        status: "NON_COMPLIANT".to_string(),
        resource_id: Some(resource_id.to_string()),
        resource_type: Some("AWS::S3::Bucket".to_string()),
        remediation_url: None,
    }
}

#[test]
fn matches_arn_before_resource_id_and_metadata() {
    let mut doc = parse_yaml(include_str!(
        "../../../../fixtures/schema/serverless_incident_remediation.p2a.yaml"
    ))
    .expect("fixture parses");
    let node = doc.pages[0]
        .topology
        .nodes
        .iter_mut()
        .find(|node| node.id == "demo_lambda")
        .expect("fixture node");
    node.aws_ref = Some(AwsResourceRef {
        arn: Some("arn:aws:lambda:us-east-1:123:function:demo".to_string()),
        resource_id: Some("demo".to_string()),
        region: Some("us-east-1".to_string()),
        source: AwsRefSource::Manual,
    });
    let matches = matching_nodes(&doc, &finding("arn:aws:lambda:us-east-1:123:function:demo"));
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].node_id, "demo_lambda");
    assert_eq!(
        matches[0].confidence,
        LiveGovernanceMatchConfidence::ExactArn
    );
}

#[test]
fn reports_unmapped_resource_without_inference() {
    let doc = parse_yaml(include_str!(
        "../../../../fixtures/schema/serverless_incident_remediation.p2a.yaml"
    ))
    .expect("fixture parses");
    assert!(matching_nodes(&doc, &finding("bucket-not-in-document")).is_empty());
}

#[test]
fn upgrades_unknown_severity_when_live_finding_is_open_and_deduplicates_evidence() {
    let mut doc = parse_yaml(include_str!(
        "../../../../fixtures/schema/serverless_incident_remediation.p2a.yaml"
    ))
    .expect("fixture parses");
    let node = doc.pages[0]
        .topology
        .nodes
        .iter_mut()
        .find(|node| node.id == "demo_lambda")
        .expect("fixture node");
    node.aws_ref = Some(AwsResourceRef {
        arn: None,
        resource_id: Some("demo".to_string()),
        region: Some("us-east-1".to_string()),
        source: AwsRefSource::Manual,
    });
    let review = ArchitectureReviewReport {
        engine_version: "1".to_string(),
        ruleset_version: "1".to_string(),
        ruleset_hash: "hash".to_string(),
        document_id: "doc".to_string(),
        document_revision: 1,
        topology_fingerprint: "fp".to_string(),
        strict_guardrails: false,
        guardrail_passed: false,
        summary: Default::default(),
        findings: vec![ArchitectureFinding {
            finding_id: "f-1".to_string(),
            rule_id: "r-1".to_string(),
            pillar: p2a_well_architected::WellArchitectedPillar::Security,
            severity: FindingSeverity::Unknown,
            status: FindingStatus::Unknown,
            affected_ids: vec!["demo_lambda".to_string()],
            title: "Title".to_string(),
            rationale: "Base".to_string(),
            evidence: Vec::new(),
            remediation: Vec::new(),
            confidence: Confidence::Low,
            source_fingerprint: "fp".to_string(),
            rule_version: "1".to_string(),
            active_waiver_id: None,
            waiver_note: None,
            autofix_available: false,
            source: FindingSource::DesignTimeRule,
            rule_default_severity: Some(FindingSeverity::High),
            authority: Some(p2a_well_architected::AwsAuthorityRef {
                wa_best_practice_id: "SEC-1".to_string(),
                security_hub_control_id: None,
                aws_config_rule_id: Some("s3-bucket-level-public-access-prohibited".to_string()),
                aws_doc_url: "https://docs.aws.amazon.com/".to_string(),
                evaluation_scope: p2a_well_architected::EvaluationScope::ConfigMetadataRequired,
            }),
        }],
    };
    let live_finding = LiveGovernanceFinding {
        source: LiveGovernanceSource::AwsConfig,
        finding_id: "config:1".to_string(),
        control_id: None,
        config_rule_id: Some("s3-bucket-level-public-access-prohibited".to_string()),
        title: "Config".to_string(),
        description: "Non-compliant".to_string(),
        severity: "LOW".to_string(),
        status: "NON_COMPLIANT".to_string(),
        resource_id: Some("demo".to_string()),
        resource_type: Some("AWS::Lambda::Function".to_string()),
        remediation_url: None,
    };
    let live = LiveGovernanceReport {
        target_kind: p2a_ports::CloudTargetKind::AwsLive,
        region: "us-east-1".to_string(),
        source_reports: Default::default(),
        findings: vec![live_finding.clone(), live_finding],
        compliance_items: Vec::new(),
        wa_summary: None,
        partial_failures: Vec::new(),
        truncated_at_limit: false,
    };
    let bundle = reconcile_review(&doc, empty_bundle(review), live);
    let reconciled = &bundle.reconciled_review.findings[0];
    assert_eq!(reconciled.status, FindingStatus::Open);
    assert_eq!(reconciled.severity, FindingSeverity::High);
    assert_eq!(
        reconciled
            .rationale
            .matches("Official AWS evidence:")
            .count(),
        1
    );
}

#[test]
fn compliant_config_items_resolve_unknown_findings() {
    let mut doc = parse_yaml(include_str!(
        "../../../../fixtures/schema/serverless_incident_remediation.p2a.yaml"
    ))
    .expect("fixture parses");
    let node = doc.pages[0]
        .topology
        .nodes
        .iter_mut()
        .find(|node| node.id == "demo_lambda")
        .expect("fixture node");
    node.aws_ref = Some(AwsResourceRef {
        arn: None,
        resource_id: Some("demo".to_string()),
        region: Some("us-east-1".to_string()),
        source: AwsRefSource::Manual,
    });
    let review = ArchitectureReviewReport {
        engine_version: "1".to_string(),
        ruleset_version: "1".to_string(),
        ruleset_hash: "hash".to_string(),
        document_id: "doc".to_string(),
        document_revision: 1,
        topology_fingerprint: "fp".to_string(),
        strict_guardrails: false,
        guardrail_passed: false,
        summary: Default::default(),
        findings: vec![ArchitectureFinding {
            finding_id: "f-2".to_string(),
            rule_id: "r-2".to_string(),
            pillar: p2a_well_architected::WellArchitectedPillar::Security,
            severity: FindingSeverity::Unknown,
            status: FindingStatus::Unknown,
            affected_ids: vec!["demo_lambda".to_string()],
            title: "Title".to_string(),
            rationale: "Base".to_string(),
            evidence: Vec::new(),
            remediation: Vec::new(),
            confidence: Confidence::Low,
            source_fingerprint: "fp".to_string(),
            rule_version: "1".to_string(),
            active_waiver_id: None,
            waiver_note: None,
            autofix_available: false,
            source: FindingSource::DesignTimeRule,
            rule_default_severity: None,
            authority: Some(p2a_well_architected::AwsAuthorityRef {
                wa_best_practice_id: "SEC-2".to_string(),
                security_hub_control_id: None,
                aws_config_rule_id: Some("S3_BUCKET_LEVEL_PUBLIC_ACCESS_PROHIBITED".to_string()),
                aws_doc_url: "https://docs.aws.amazon.com/".to_string(),
                evaluation_scope: p2a_well_architected::EvaluationScope::ConfigMetadataRequired,
            }),
        }],
    };
    let live = LiveGovernanceReport {
        target_kind: p2a_ports::CloudTargetKind::AwsLive,
        region: "us-east-1".to_string(),
        source_reports: Default::default(),
        findings: Vec::new(),
        compliance_items: vec![LiveConfigComplianceItem {
            config_rule_id: "s3-bucket-level-public-access-prohibited".to_string(),
            resource_id: Some("demo".to_string()),
            resource_type: Some("AWS::Lambda::Function".to_string()),
            compliance_type: "COMPLIANT".to_string(),
            region: Some("us-east-1".to_string()),
        }],
        wa_summary: None,
        partial_failures: Vec::new(),
        truncated_at_limit: false,
    };
    let bundle = reconcile_review(&doc, empty_bundle(review), live);
    let reconciled = &bundle.reconciled_review.findings[0];
    assert_eq!(reconciled.status, FindingStatus::Resolved);
    assert_eq!(reconciled.source, FindingSource::AwsConfig);
    assert!(bundle.unmapped_findings.is_empty());
}

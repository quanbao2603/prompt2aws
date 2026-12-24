//! Wave G1 tests: verified AWS Authority catalog parity, finding provenance/defaults,
//! `SEC-EDGE-WAF-001` vs `SEC-CLOUDFRONT-WAF-001` deduplication, and WAF/KMS/Lambda topology inference.

use std::collections::BTreeSet;

use p2a_schema::parse_yaml;
use p2a_well_architected::{
    render_review_markdown, review_architecture, ArchitectureFinding, AwsAuthorityRef,
    EvaluationScope, FindingSeverity, FindingSource, FindingStatus, ReviewOptions, RuleRegistry,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn all_38_builtin_rules_expose_verified_aws_authority_metadata() {
    let registry = RuleRegistry::default_aws_rules();
    let catalog = registry.catalog();
    assert_eq!(catalog.len(), 38);

    let mut seen_ids = BTreeSet::new();
    let mut topo_count = 0usize;
    let mut config_count = 0usize;
    for def in &catalog {
        assert!(
            seen_ids.insert(def.rule_id.as_str()),
            "duplicate rule_id '{}' in built-in catalog",
            def.rule_id
        );
        let auth = def
            .authority
            .as_ref()
            .unwrap_or_else(|| unreachable!("rule '{}' missing authority", def.rule_id));
        assert!(
            !auth.wa_best_practice_id.trim().is_empty(),
            "rule '{}' has empty wa_best_practice_id",
            def.rule_id
        );
        assert!(
            auth.aws_doc_url.starts_with("https://docs.aws.amazon.com/"),
            "rule '{}' has non-official aws_doc_url '{}'",
            def.rule_id,
            auth.aws_doc_url
        );
        if let Some(ref sh) = auth.security_hub_control_id {
            assert!(!sh.trim().is_empty(), "empty security_hub_control_id");
        }
        if let Some(ref cfg) = auth.aws_config_rule_id {
            assert!(!cfg.trim().is_empty(), "empty aws_config_rule_id");
        }
        match auth.evaluation_scope {
            EvaluationScope::TopologyVerifiable => topo_count += 1,
            EvaluationScope::ConfigMetadataRequired => config_count += 1,
        }
    }
    assert!(topo_count >= 5, "expected topology-verifiable rules");
    assert!(
        config_count >= 20,
        "expected config-metadata-required rules"
    );
}

#[test]
fn emitted_findings_inherit_source_default_severity_authority_and_keep_json_backcompat(
) -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let report = review_architecture(
        &doc,
        &ReviewOptions {
            include_not_applicable: true,
            ..Default::default()
        },
    )?;
    assert!(!report.findings.is_empty());

    for f in &report.findings {
        assert_eq!(f.source, FindingSource::DesignTimeRule);
        assert!(
            f.rule_default_severity.is_some(),
            "finding '{}' ({}) missing rule_default_severity",
            f.finding_id,
            f.rule_id
        );
        let auth = f.authority.as_ref().ok_or_else(|| {
            format!(
                "finding '{}' ({}) missing authority",
                f.finding_id, f.rule_id
            )
        })?;
        assert!(!auth.wa_best_practice_id.is_empty());
        assert!(auth.aws_doc_url.starts_with("https://docs.aws.amazon.com/"));
    }

    // Unknown findings preserve status=Unknown/severity=Unknown while exposing non-Unknown default severity.
    let s3_unknown = report
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-S3-PUBLIC-001" && f.status == FindingStatus::Unknown)
        .ok_or("expected Unknown SEC-S3-PUBLIC-001 finding")?;
    assert_eq!(s3_unknown.severity, FindingSeverity::Unknown);
    assert_eq!(
        s3_unknown.rule_default_severity,
        Some(FindingSeverity::High)
    );
    assert_eq!(
        s3_unknown
            .authority
            .as_ref()
            .and_then(|a| a.security_hub_control_id.as_deref()),
        Some("S3.8")
    );

    // Markdown report renders verified AWS Authority badges and official docs link.
    let md = render_review_markdown(&report);
    assert!(md.contains("**AWS Authority:**"));
    assert!(md.contains("FSBP `S3.8`"));
    assert!(md.contains("https://docs.aws.amazon.com/"));

    let mut hostile = report.clone();
    if let Some(finding) = hostile.findings.first_mut() {
        finding.authority = Some(AwsAuthorityRef {
            wa_best_practice_id: "SEC08-BP01".to_string(),
            security_hub_control_id: None,
            aws_config_rule_id: None,
            aws_doc_url: "https://docs.aws.amazon.com/path/)[click](https://attacker.example"
                .to_string(),
            evaluation_scope: EvaluationScope::ConfigMetadataRequired,
        });
    }
    assert!(!render_review_markdown(&hostile).contains("attacker.example"));

    // Backward-compatible JSON deserialization when new fields are omitted.
    let legacy_json = serde_json::json!({
        "finding_id": "fnd_legacy_1",
        "rule_id": "SEC-S3-PUBLIC-001",
        "pillar": "security",
        "severity": "high",
        "status": "open",
        "affected_ids": ["s3_1"],
        "title": "Legacy finding",
        "rationale": "Legacy rationale",
        "evidence": [],
        "remediation": [],
        "confidence": "high",
        "source_fingerprint": "sha256:abc",
        "rule_version": "1.0"
    });
    let parsed: ArchitectureFinding = serde_json::from_value(legacy_json)?;
    assert_eq!(parsed.source, FindingSource::DesignTimeRule);
    assert_eq!(parsed.rule_default_severity, None);
    assert_eq!(parsed.authority, None);
    Ok(())
}

#[test]
fn waf_rules_deduplicate_cloudfront_and_infer_connected_waf_topology() -> TestResult {
    // CloudFront alone without WAF -> evaluated ONLY by SEC-CLOUDFRONT-WAF-001 (never SEC-EDGE-WAF-001).
    let cf_only = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cf_dedup", title: "CF Deduplication" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cf_bare"
          label: "Bare CloudFront"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
"#,
    )?;
    let rep_cf_only = review_architecture(&cf_only, &ReviewOptions::default())?;
    assert!(rep_cf_only.findings.iter().any(|f| {
        f.rule_id == "SEC-CLOUDFRONT-WAF-001"
            && f.status == FindingStatus::Unknown
            && f.affected_ids.contains(&"cf_bare".to_string())
    }));
    assert!(
        !rep_cf_only
            .findings
            .iter()
            .any(|f| f.rule_id == "SEC-EDGE-WAF-001"),
        "SEC-EDGE-WAF-001 must NEVER fire on CloudFront distributions"
    );

    // Only direct traffic edges establish WAF intent; sibling/parent proximity is insufficient evidence.
    // A direct edge clears Unknown, while unconnected and indirect-only resources remain in the checklist.
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "waf_topo", title: "WAF Topology Inference" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      containers:
        - id: "edge_group"
          kind: "component_group"
          label: "Edge Group"
        - id: "alb_subnet"
          kind: "public_subnet"
          label: "Public Subnet"
      nodes:
        - id: "waf_direct"
          label: "Edge WAF"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "waf", kind: "service", slug: "aws-waf" }
        - id: "cf_direct"
          label: "CF Direct WAF"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
        - id: "alb_direct"
          label: "ALB Direct WAF"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "alb", kind: "service", slug: "elastic-load-balancing" }
        - id: "apigw_direct"
          label: "API Direct WAF"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "api", kind: "service", slug: "amazon-api-gateway" }
        - id: "waf_sibling"
          label: "Group WAF"
          parent: "edge_group"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "waf", kind: "service", slug: "aws-waf" }
        - id: "cf_sibling"
          label: "CF Sibling WAF"
          parent: "edge_group"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
        - id: "s3_sibling"
          label: "Origin S3"
          parent: "edge_group"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
        - id: "alb_parent_waf"
          label: "ALB Parent WAF"
          parent: "alb_subnet"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "alb", kind: "service", slug: "elastic-load-balancing" }
        - id: "alb_unprotected"
          label: "Bare ALB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "alb", kind: "service", slug: "elastic-load-balancing" }
        - id: "alb_disabled"
          label: "Disabled WAF ALB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "alb", kind: "service", slug: "elastic-load-balancing" }
          metadata: { waf_enabled: false }
      edges:
        - { id: "e1", from: "waf_direct", to: "cf_direct", label: "WAF WebACL association", relation: "traffic" }
        - { id: "e2", from: "waf_direct", to: "alb_direct", label: "WAF WebACL association", relation: "traffic" }
        - { id: "e3", from: "waf_direct", to: "apigw_direct", label: "WAF WebACL association", relation: "traffic" }
        - { id: "e4", from: "waf_sibling", to: "s3_sibling", relation: "traffic" }
        - { id: "e5", from: "waf_direct", to: "alb_subnet", relation: "traffic" }
        - { id: "e6", from: "waf_direct", to: "alb_disabled", relation: "traffic" }
"#,
    )?;
    let rep = review_architecture(&doc, &ReviewOptions::default())?;
    for protected_id in ["cf_direct", "alb_direct", "apigw_direct"] {
        assert!(
            !rep.findings.iter().any(|f| {
                matches!(
                    f.rule_id.as_str(),
                    "SEC-CLOUDFRONT-WAF-001" | "SEC-EDGE-WAF-001"
                ) && f.affected_ids.contains(&protected_id.to_string())
            }),
            "expected WAF topology inference to clear finding on '{protected_id}'"
        );
    }
    for indirect_only_id in ["cf_sibling", "alb_parent_waf"] {
        assert!(
            rep.findings.iter().any(|f| {
                (f.rule_id == "SEC-CLOUDFRONT-WAF-001" || f.rule_id == "SEC-EDGE-WAF-001")
                    && f.status == FindingStatus::Unknown
                    && f.affected_ids.contains(&indirect_only_id.to_string())
            }),
            "indirect WAF proximity must not clear posture for '{indirect_only_id}'"
        );
    }
    assert!(rep.findings.iter().any(|f| {
        f.rule_id == "SEC-EDGE-WAF-001"
            && f.status == FindingStatus::Unknown
            && f.affected_ids.contains(&"alb_unprotected".to_string())
    }));
    assert!(rep.findings.iter().any(|f| {
        f.rule_id == "SEC-EDGE-WAF-001"
            && f.status == FindingStatus::Open
            && f.affected_ids.contains(&"alb_disabled".to_string())
    }));
    Ok(())
}

#[test]
fn kms_direct_edge_inference_eliminates_false_unknown_on_storage_and_ssm() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "kms_topo", title: "KMS Topology Inference" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "kms_cmk"
          label: "App CMK"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "kms", kind: "service", slug: "aws-key-management-service" }
          metadata: { key_rotation_enabled: true }
        - id: "s3_kms"
          label: "KMS S3"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
        - id: "rds_kms"
          label: "KMS RDS"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "rds", kind: "service", slug: "amazon-rds" }
        - id: "ddb_kms"
          label: "KMS DDB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ddb", kind: "service", slug: "amazon-dynamodb" }
        - id: "ssm_kms"
          label: "KMS SSM Param"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ssm", kind: "service", slug: "aws-systems-manager" }
          iac: { resource_type: "aws_ssm_parameter" }
          metadata: { parameter_type: "SecureString", require_cmk: true }
        - id: "s3_unencrypted_explicit"
          label: "Explicit Unencrypted S3"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { encrypted: false }
        - id: "s3_bare"
          label: "Bare S3"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
        - id: "s3_nonsemantic_edge"
          label: "S3 with unrelated flow to KMS"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
        - id: "ssm_bare"
          label: "Bare SSM Param"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ssm", kind: "service", slug: "aws-systems-manager" }
          iac: { resource_type: "aws_ssm_parameter" }
      edges:
        - { id: "e1", from: "s3_kms", to: "kms_cmk", label: "KMS encryption key", relation: "auth" }
        - { id: "e2", from: "kms_cmk", to: "rds_kms", label: "KMS encryption key", relation: "auth" }
        - { id: "e3", from: "ddb_kms", to: "kms_cmk", label: "KMS encryption key", relation: "auth" }
        - { id: "e4", from: "ssm_kms", to: "kms_cmk", label: "KMS encryption key", relation: "auth" }
        - { id: "e5", from: "s3_unencrypted_explicit", to: "kms_cmk", relation: "auth" }
        - { id: "e6", from: "s3_nonsemantic_edge", to: "kms_cmk", relation: "traffic" }
"#,
    )?;
    let rep = review_architecture(&doc, &ReviewOptions::default())?;

    for id in ["s3_kms", "rds_kms", "ddb_kms"] {
        assert!(
            !rep.findings.iter().any(|f| {
                f.rule_id == "SEC-ENCRYPTION-MISSING-001"
                    && f.affected_ids.contains(&id.to_string())
            }),
            "KMS-connected '{id}' must not emit SEC-ENCRYPTION-MISSING-001"
        );
    }
    assert!(
        !rep.findings.iter().any(|f| {
            f.rule_id == "SEC-SSM-SECURESTRING-KMS-001"
                && f.affected_ids.contains(&"ssm_kms".to_string())
        }),
        "KMS-connected SSM parameter must not emit Unknown"
    );
    // Explicit encrypted=false still fires Open even if KMS edge exists.
    assert!(rep.findings.iter().any(|f| {
        f.rule_id == "SEC-ENCRYPTION-MISSING-001"
            && f.status == FindingStatus::Open
            && f.affected_ids
                .contains(&"s3_unencrypted_explicit".to_string())
    }));
    // Truly bare nodes still emit Unknown (never silently pass).
    for id in ["s3_bare", "s3_nonsemantic_edge"] {
        assert!(
            rep.findings.iter().any(|f| {
                f.rule_id == "SEC-ENCRYPTION-MISSING-001"
                    && f.status == FindingStatus::Unknown
                    && f.affected_ids.contains(&id.to_string())
            }),
            "non-key-authority topology must not clear encryption Unknown for '{id}'"
        );
    }
    assert!(rep.findings.iter().any(|f| {
        f.rule_id == "SEC-SSM-SECURESTRING-KMS-001"
            && f.status == FindingStatus::Unknown
            && f.affected_ids.contains(&"ssm_bare".to_string())
    }));
    Ok(())
}

#[test]
fn public_database_missing_configuration_is_unknown_not_implicitly_safe() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "database_exposure", title: "Database Exposure Evidence" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      containers:
        - id: "public_subnet"
          kind: "public_subnet"
          label: "Public Subnet"
      nodes:
        - id: "db_unknown"
          label: "Unverified RDS"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "rds", kind: "service", slug: "amazon-rds" }
        - id: "db_private"
          label: "Private RDS"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "rds", kind: "service", slug: "amazon-rds" }
          metadata: { publicly_accessible: false }
        - id: "db_public_subnet"
          label: "RDS in Public Subnet"
          parent: "public_subnet"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "rds", kind: "service", slug: "amazon-rds" }
          metadata: { publicly_accessible: false }
"#,
    )?;
    let report = review_architecture(&doc, &ReviewOptions::default())?;
    let has_status = |id: &str, status| {
        report.findings.iter().any(|finding| {
            finding.rule_id == "SEC-PUBLIC-DATABASE-001"
                && finding.status == status
                && finding.affected_ids.iter().any(|affected| affected == id)
        })
    };

    assert!(has_status("db_unknown", FindingStatus::Unknown));
    assert!(!report.findings.iter().any(|finding| {
        finding.rule_id == "SEC-PUBLIC-DATABASE-001"
            && finding
                .affected_ids
                .iter()
                .any(|affected| affected == "db_private")
    }));
    assert!(has_status("db_public_subnet", FindingStatus::Open));
    assert_eq!(
        report
            .findings
            .iter()
            .find(|finding| {
                finding.rule_id == "SEC-PUBLIC-DATABASE-001"
                    && finding
                        .affected_ids
                        .iter()
                        .any(|affected| affected == "db_unknown")
            })
            .and_then(|finding| finding.rule_default_severity),
        Some(FindingSeverity::Critical)
    );
    Ok(())
}

#[test]
fn lambda_dlq_edge_inference_eliminates_false_unknown_and_supports_metadata_aliases() -> TestResult
{
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "lambda_dlq_topo", title: "Lambda DLQ Topology" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "fn_sqs_dlq"
          label: "Order Processor"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "orders_dlq"
          label: "Failed Orders Queue"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sqs", kind: "service", slug: "amazon-simple-queue-service" }
        - id: "fn_sns_on_failure"
          label: "Alert Processor"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "sns_alerts"
          label: "Ops Alerts Topic"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sns", kind: "service", slug: "amazon-simple-notification-service" }
        - id: "fn_bare"
          label: "Bare Lambda"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "s3_alias"
          label: "Alias S3"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { lifecycle_policy: true }
        - id: "cw_alias"
          label: "Alias Log Group"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cw", kind: "service", slug: "amazon-cloudwatch" }
          iac: { resource_type: "aws_cloudwatch_log_group" }
          metadata: { log_retention_days: 30 }
        - id: "apigw_alias"
          label: "Alias API"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "api", kind: "service", slug: "amazon-api-gateway" }
          metadata: { authorizer_configured: true }
      edges:
        - { id: "e_to_dlq", from: "fn_sqs_dlq", to: "orders_dlq", relation: "event_trigger" }
        - { id: "e_on_failure_sns", from: "fn_sns_on_failure", to: "sns_alerts", label: "on-failure", relation: "event_trigger" }
"#,
    )?;
    let rep = review_architecture(&doc, &ReviewOptions::default())?;

    for id in ["fn_sqs_dlq", "fn_sns_on_failure"] {
        assert!(
            !rep.findings.iter().any(|f| {
                f.rule_id == "REL-LAMBDA-FAILURE-001" && f.affected_ids.contains(&id.to_string())
            }),
            "DLQ/on-failure connected Lambda '{id}' must not emit Unknown"
        );
    }
    assert!(rep.findings.iter().any(|f| {
        f.rule_id == "REL-LAMBDA-FAILURE-001"
            && f.status == FindingStatus::Unknown
            && f.affected_ids.contains(&"fn_bare".to_string())
    }));
    assert!(!rep.findings.iter().any(|f| {
        f.rule_id == "SUS-S3-LIFECYCLE-001" && f.affected_ids.contains(&"s3_alias".to_string())
    }));
    assert!(!rep.findings.iter().any(|f| {
        f.rule_id == "OPS-LOG-RETENTION-001" && f.affected_ids.contains(&"cw_alias".to_string())
    }));
    assert!(!rep.findings.iter().any(|f| {
        f.rule_id == "SEC-APIGW-AUTH-001" && f.affected_ids.contains(&"apigw_alias".to_string())
    }));
    Ok(())
}

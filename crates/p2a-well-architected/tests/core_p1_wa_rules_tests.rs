//! `CORE-P1-4` & `CORE-P1-5` Well-Architected rules, path-level bottlenecks, and budget coverage tests.

use p2a_schema::parse_yaml;
use p2a_well_architected::{
    builtin_rule_catalog, review_architecture, FindingStatus, ReviewOptions,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn path_level_sync_bottleneck_ignores_unrelated_queue_and_flags_uncached_compute_to_db(
) -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "perf_path", title: "Perf Path Check" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "unrelated_sqs"
          label: "Unrelated Audit Queue"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sqs", kind: "service", slug: "amazon-simple-queue-service" }
        - id: "c1"
          label: "Caller 1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "c2"
          label: "Caller 2"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "c3"
          label: "Caller 3"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "c4"
          label: "Caller 4"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "ecs_api"
          label: "ECS API"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ecs", kind: "service", slug: "amazon-elastic-container-service" }
        - id: "rds_main"
          label: "RDS Main"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "rds", kind: "service", slug: "amazon-rds" }
      edges:
        - { id: "e1", from: "c1", to: "ecs_api" }
        - { id: "e2", from: "c2", to: "ecs_api" }
        - { id: "e3", from: "c3", to: "ecs_api" }
        - { id: "e4", from: "c4", to: "ecs_api" }
        - { id: "e5", from: "ecs_api", to: "rds_main" }
"#,
    )?;
    let rep = review_architecture(&doc, &ReviewOptions::default())?;
    let perf_findings: Vec<_> = rep
        .findings
        .iter()
        .filter(|f| f.rule_id == "PERF-BOTTLENECK-001")
        .collect();
    assert!(
        perf_findings
            .iter()
            .any(|f| f.affected_ids.contains(&"ecs_api".to_string())),
        "unrelated SQS on page must NOT silence fan-in bottleneck on ecs_api"
    );
    assert!(
        perf_findings
            .iter()
            .any(|f| f.affected_ids.contains(&"rds_main".to_string())),
        "direct Compute->DB path without ElastiCache on path must be flagged"
    );

    // Adding ElastiCache on path clears Compute->DB finding for ecs_api->rds_main.
    let cached_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "perf_cached", title: "Perf Cached" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ecs_api"
          label: "ECS API"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ecs", kind: "service", slug: "amazon-elastic-container-service" }
        - id: "redis"
          label: "ElastiCache"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec", kind: "service", slug: "amazon-elasticache" }
        - id: "rds_main"
          label: "RDS Main"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "rds", kind: "service", slug: "amazon-rds" }
      edges:
        - { id: "e1", from: "ecs_api", to: "redis" }
        - { id: "e2", from: "ecs_api", to: "rds_main" }
"#,
    )?;
    let rep_cached = review_architecture(&cached_doc, &ReviewOptions::default())?;
    assert!(
        !rep_cached
            .findings
            .iter()
            .any(|f| f.rule_id == "PERF-BOTTLENECK-001"),
        "ElastiCache on path satisfies Compute->DB check"
    );
    Ok(())
}

#[test]
fn six_new_performance_sustainability_security_reliability_rules_evaluate_accurately() -> TestResult
{
    assert_eq!(builtin_rule_catalog().len(), 38);

    // Open findings when anti-patterns / disabled flags are present.
    let bad = parse_yaml(
        r#"
schema_version: 1
meta: { id: "bad_p14", title: "Bad P1-4" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "nat1"
          label: "NAT GW"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "nat", kind: "service", slug: "nat-gateway" }
        - id: "s3_raw"
          label: "Raw Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { lifecycle_enabled: false, vpc_gateway_endpoint: false }
        - id: "ec2_x86"
          label: "Legacy EC2"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2" }
          pricing: { sku: "t3.medium" }
        - id: "ddb"
          label: "Orders Table"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ddb", kind: "service", slug: "amazon-dynamodb" }
          metadata: { pitr_enabled: false }
        - id: "alb1"
          label: "Public ALB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "alb", kind: "service", slug: "elastic-load-balancing" }
          metadata: { waf_enabled: false }
        - id: "kms1"
          label: "App CMK"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "kms", kind: "service", slug: "aws-key-management-service" }
          metadata: { enable_key_rotation: false }
"#,
    )?;
    let rep_bad = review_architecture(&bad, &ReviewOptions::default())?;
    for expected_rule in [
        "PERF-VPC-ENDPOINT-001",
        "SUS-GRAVITON-RIGHTSIZE-001",
        "SUS-S3-LIFECYCLE-001",
        "REL-DYNAMODB-PITR-001",
        "SEC-EDGE-WAF-001",
        "SEC-KMS-ROTATION-001",
    ] {
        assert!(
            rep_bad
                .findings
                .iter()
                .any(|f| f.rule_id == expected_rule && f.status == FindingStatus::Open),
            "expected Open finding for {expected_rule}"
        );
    }

    // Passing configuration clears all 6 rules.
    let good = parse_yaml(
        r#"
schema_version: 1
meta: { id: "good_p14", title: "Good P1-4" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "nat1"
          label: "NAT GW"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "nat", kind: "service", slug: "nat-gateway" }
        - id: "vpce"
          label: "S3 Gateway Endpoint"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "vpce", kind: "service", slug: "vpc-endpoint" }
        - id: "s3_ok"
          label: "Lifecycle Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { lifecycle_enabled: true }
        - id: "ec2_arm"
          label: "Graviton EC2"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2" }
          pricing: { sku: "t4g.medium" }
        - id: "ddb_ok"
          label: "Orders Table"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ddb", kind: "service", slug: "amazon-dynamodb" }
          metadata: { pitr_enabled: true }
        - id: "alb_ok"
          label: "Protected ALB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "alb", kind: "service", slug: "elastic-load-balancing" }
          metadata: { waf_web_acl_id: "arn:aws:wafv2:us-east-1:111122223333:regional/webacl/app/abc" }
        - id: "kms_ok"
          label: "Rotated CMK"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "kms", kind: "service", slug: "aws-key-management-service" }
          metadata: { enable_key_rotation: true }
"#,
    )?;
    let rep_good = review_architecture(&good, &ReviewOptions::default())?;
    for rule_id in [
        "PERF-VPC-ENDPOINT-001",
        "SUS-GRAVITON-RIGHTSIZE-001",
        "SUS-S3-LIFECYCLE-001",
        "REL-DYNAMODB-PITR-001",
        "SEC-EDGE-WAF-001",
        "SEC-KMS-ROTATION-001",
    ] {
        assert!(
            !rep_good.findings.iter().any(|f| f.rule_id == rule_id),
            "expected {rule_id} to pass cleanly"
        );
    }
    Ok(())
}

#[test]
fn budget_exceeded_rule_never_passes_incomplete_or_missing_estimates() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "budget_doc", title: "Budget Doc" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "s3_1"
          label: "Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
"#,
    )?;

    // 1. Complete & under limit (including $0.0 budget with $0.0 cost) -> Pass.
    let rep_zero = review_architecture(
        &doc,
        &ReviewOptions {
            monthly_budget_usd: Some(0.0),
            estimated_monthly_usd: Some(0.0),
            ..Default::default()
        },
    )?;
    assert!(!rep_zero
        .findings
        .iter()
        .any(|f| f.rule_id == "COST-BUDGET-EXCEEDED-001"));

    // 2. Zero budget with positive cost -> Open.
    let rep_zero_exceeded = review_architecture(
        &doc,
        &ReviewOptions {
            monthly_budget_usd: Some(0.0),
            estimated_monthly_usd: Some(0.50),
            ..Default::default()
        },
    )?;
    assert!(rep_zero_exceeded
        .findings
        .iter()
        .any(|f| { f.rule_id == "COST-BUDGET-EXCEEDED-001" && f.status == FindingStatus::Open }));

    // 3. Partial pricing <= budget -> Unknown (MUST NOT silently pass!).
    let rep_partial = review_architecture(
        &doc,
        &ReviewOptions {
            monthly_budget_usd: Some(100.0),
            estimated_monthly_usd: Some(12.0),
            unpriced_node_ids: vec!["custom_unknown".to_string()],
            ..Default::default()
        },
    )?;
    assert!(rep_partial.findings.iter().any(|f| {
        f.rule_id == "COST-BUDGET-EXCEEDED-001" && f.status == FindingStatus::Unknown
    }));

    // 4. Unavailable estimate (None) -> Unknown (MUST NOT silently pass as $0!).
    let rep_unavail = review_architecture(
        &doc,
        &ReviewOptions {
            monthly_budget_usd: Some(100.0),
            estimated_monthly_usd: None,
            ..Default::default()
        },
    )?;
    assert!(rep_unavail.findings.iter().any(|f| {
        f.rule_id == "COST-BUDGET-EXCEEDED-001" && f.status == FindingStatus::Unknown
    }));

    // 5. Invalid NaN / negative budget -> Unknown.
    for bad_budget in [f64::NAN, -1.0] {
        let rep_bad = review_architecture(
            &doc,
            &ReviewOptions {
                monthly_budget_usd: Some(bad_budget),
                estimated_monthly_usd: Some(10.0),
                ..Default::default()
            },
        )?;
        assert!(rep_bad.findings.iter().any(|f| {
            f.rule_id == "COST-BUDGET-EXCEEDED-001" && f.status == FindingStatus::Unknown
        }));
    }
    Ok(())
}

//! Pricing provenance regression tests: ECS control-plane free tier, transparent bulk formulas,
//! baseline assumption text, and the non-blocking `only_missing` sync planner.

use std::collections::BTreeMap;

use p2a_application::{
    aws_service_codes_for_document, estimate_offline_for_page,
    estimate_offline_for_page_with_snapshot, PriceBasis, PricingEstimateOptions,
};
use p2a_ports::{BulkPricingSnapshotData, BulkSkuRate, PriceUnit};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn snapshot(region: &str, rates: &[(&str, PriceUnit, f64)]) -> BulkPricingSnapshotData {
    let mut per_service = BTreeMap::new();
    for (code, unit, price) in rates {
        per_service.insert(
            (*code).to_string(),
            BulkSkuRate {
                unit: *unit,
                unit_price_usd: *price,
                sku_code: Some(format!("SKU_{code}")),
                description: format!("{code} bulk rate"),
            },
        );
    }
    let mut region_rates = BTreeMap::new();
    region_rates.insert(region.to_string(), per_service);
    BulkPricingSnapshotData {
        schema_version: 1,
        publication_date: "2026-12-15T00:00:00Z".to_string(),
        offer_version: "v1".to_string(),
        content_hash: "sha256:provenance".to_string(),
        source_urls: Vec::new(),
        region_rates,
    }
}

const ECS_AND_FARGATE_DOC: &str = r#"
schema_version: 1
meta: { id: "ecs_doc", title: "ECS" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ecs_cluster"
          kind: "service"
          label: "ECS"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ecs", kind: "service", slug: "amazon-elastic-container-service", asset: "ecs.svg" }
        - id: "fargate_1"
          kind: "service"
          label: "Fargate"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "fargate", kind: "service", slug: "aws-fargate", asset: "fargate.svg" }
"#;

#[test]
fn ecs_control_plane_is_free_and_not_overwritten_by_bulk_ecs_rates() -> TestResult {
    let doc = parse_yaml(ECS_AND_FARGATE_DOC)?;
    let snap = snapshot("us-east-1", &[("AmazonECS", PriceUnit::PerHour, 0.04)]);
    let report = estimate_offline_for_page_with_snapshot(
        &doc,
        &PricingEstimateOptions::default(),
        Some(&snap),
    )?;

    let ecs = report
        .line_items
        .iter()
        .find(|l| l.node_id == "ecs_cluster")
        .ok_or("missing ecs line")?;
    assert_eq!(ecs.price_basis, PriceBasis::FreeTierZero);
    assert_eq!(ecs.monthly_usd_est, 0.0);

    let fargate = report
        .line_items
        .iter()
        .find(|l| l.node_id == "fargate_1")
        .ok_or("missing fargate line")?;
    assert_eq!(fargate.price_basis, PriceBasis::AwsBulkSnapshot);
    assert!(fargate.monthly_usd_est > 0.0);
    Ok(())
}

#[test]
fn sync_service_codes_skip_free_ecs_but_keep_fargate() -> TestResult {
    let doc = parse_yaml(ECS_AND_FARGATE_DOC)?;
    let codes = aws_service_codes_for_document(&doc);
    assert_eq!(codes, vec!["AmazonECS".to_string()]);

    let ecs_only = parse_yaml(
        r#"
schema_version: 1
meta: { id: "ecs_only", title: "ECS only" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ecs_cluster"
          kind: "service"
          label: "ECS"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ecs", kind: "service", slug: "amazon-elastic-container-service", asset: "ecs.svg" }
"#,
    )?;
    assert!(aws_service_codes_for_document(&ecs_only).is_empty());
    Ok(())
}

#[test]
fn bulk_alb_formula_is_calculator_verifiable_and_marks_fixed_base() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "alb_doc", title: "ALB" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "alb_1"
          kind: "service"
          label: "ALB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "elb", kind: "service", slug: "elb", asset: "alb.svg" }
"#,
    )?;
    let snap = snapshot("us-east-1", &[("AWSELB", PriceUnit::PerHour, 0.0225)]);
    let report = estimate_offline_for_page_with_snapshot(
        &doc,
        &PricingEstimateOptions::default(),
        Some(&snap),
    )?;
    let line = report.line_items.first().ok_or("missing alb line")?;
    assert_eq!(line.price_basis, PriceBasis::AwsBulkSnapshot);
    assert!(
        (line.monthly_usd_est - 16.43).abs() < 0.01,
        "est={}",
        line.monthly_usd_est
    );
    assert!(line
        .formula_breakdown
        .contains("$0.0225/hr x 730h x qty 1.00"));
    assert!(line.formula_breakdown.contains("(fixed base; excl. LCU)"));
    Ok(())
}

#[test]
fn bulk_cloudfront_formula_shows_gb_and_rate() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cf_doc", title: "CF" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cf_1"
          kind: "service"
          label: "CloudFront"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront", asset: "cf.svg" }
          metadata: { data_transfer_gb: 100 }
"#,
    )?;
    let snap = snapshot(
        "us-east-1",
        &[("AmazonCloudFront", PriceUnit::PerGb, 0.085)],
    );
    let report = estimate_offline_for_page_with_snapshot(
        &doc,
        &PricingEstimateOptions::default(),
        Some(&snap),
    )?;
    let line = report.line_items.first().ok_or("missing cloudfront line")?;
    assert_eq!(line.price_basis, PriceBasis::AwsBulkSnapshot);
    assert!(
        (line.monthly_usd_est - 8.50).abs() < 0.01,
        "est={}",
        line.monthly_usd_est
    );
    assert!(line.formula_breakdown.contains("$0.0850/GB x 100 GB"));
    Ok(())
}

#[test]
fn baseline_formula_carries_assumption_text_and_keeps_assumption_field() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "baseline_doc", title: "Baseline" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "elb_1"
          kind: "service"
          label: "ELB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "elb", kind: "service", slug: "elb", asset: "elb.svg" }
"#,
    )?;
    let report = estimate_offline_for_page(&doc, &PricingEstimateOptions::default())?;
    let line = report.line_items.first().ok_or("missing elb line")?;
    assert_eq!(line.price_basis, PriceBasis::EmbeddedOfficialSnapshot);
    assert!(line.formula_breakdown.contains("1 ALB/NLB + LCU baseline"));
    assert_eq!(line.assumption, "1 ALB/NLB + LCU baseline");
    Ok(())
}

#[test]
fn saved_bulk_sku_codes_resolve_against_bulk_snapshot_and_free_alarm_stays_free() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "healing", title: "AWS Healing" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "bedrock"
          kind: "service"
          label: "Amazon Bedrock"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "bedrock", kind: "service", slug: "amazon-bedrock", asset: "bedrock.svg" }
          pricing: { region: "us-east-1", sku: "23AVXUXVTBTRAACY", quantity: 2.0 }
        - id: "cw_logs"
          kind: "service"
          label: "CloudWatch Logs"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cw", kind: "service", slug: "amazon-cloudwatch", asset: "cw.svg" }
          pricing: { region: "us-east-1", sku: "9V7WF4UJYPUBZH76", quantity: 1.0 }
        - id: "cw_alarm"
          kind: "service"
          label: "CloudWatch Alarm"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cw_alarm", kind: "service", slug: "amazon-cloudwatch-alarm", asset: "cw.svg" }
        - id: "bad_node"
          kind: "service"
          label: "Bad SKU"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cw", kind: "service", slug: "amazon-cloudwatch", asset: "cw.svg" }
          pricing: { region: "us-east-1", sku: "bad.sku", quantity: 1.0 }
"#,
    )?;
    let mut per_service = BTreeMap::new();
    per_service.insert(
        "AmazonBedrock".to_string(),
        BulkSkuRate {
            unit: PriceUnit::Per1kTokens,
            unit_price_usd: 0.003,
            sku_code: Some("23AVXUXVTBTRAACY".to_string()),
            description: "Bedrock On-Demand tokens".to_string(),
        },
    );
    per_service.insert(
        "AmazonCloudWatch".to_string(),
        BulkSkuRate {
            unit: PriceUnit::PerHour,
            unit_price_usd: 0.0069,
            sku_code: Some("9V7WF4UJYPUBZH76".to_string()),
            description: "CloudWatch metric/month".to_string(),
        },
    );
    let mut region_rates = BTreeMap::new();
    region_rates.insert("us-east-1".to_string(), per_service);
    let snap = BulkPricingSnapshotData {
        schema_version: 1,
        publication_date: "2026-12-19T00:00:00Z".to_string(),
        offer_version: "v1".to_string(),
        content_hash: "sha256:healing".to_string(),
        source_urls: Vec::new(),
        region_rates,
    };
    let report = estimate_offline_for_page_with_snapshot(
        &doc,
        &PricingEstimateOptions::default(),
        Some(&snap),
    )?;
    let bedrock = report
        .line_items
        .iter()
        .find(|l| l.node_id == "bedrock")
        .ok_or("missing bedrock line")?;
    assert_eq!(bedrock.price_basis, PriceBasis::AwsBulkSnapshot);
    assert_eq!(bedrock.sku.as_deref(), Some("23AVXUXVTBTRAACY"));
    assert_eq!(bedrock.quantity, Some(2.0));

    let cw_logs = report
        .line_items
        .iter()
        .find(|l| l.node_id == "cw_logs")
        .ok_or("missing cw_logs line")?;
    assert_eq!(cw_logs.price_basis, PriceBasis::AwsBulkSnapshot);
    assert!(
        (cw_logs.monthly_usd_est - 5.04).abs() < 0.02,
        "est={}",
        cw_logs.monthly_usd_est
    );

    let cw_alarm = report
        .line_items
        .iter()
        .find(|l| l.node_id == "cw_alarm")
        .ok_or("missing cw_alarm line")?;
    assert_eq!(cw_alarm.price_basis, PriceBasis::FreeTierZero);
    assert_eq!(cw_alarm.monthly_usd_est, 0.0);

    assert_eq!(report.unknown_sku_node_ids, vec!["bad_node".to_string()]);
    Ok(())
}

//! Contract tests for `CORE-P2-3`: service defaults, relation-aware routing, load curve, and queue depth.

use std::error::Error;

use p2a_ports::NeverCancelled;
use p2a_schema::parse_yaml;
use p2a_schema::profiles::SimulationRunStatus;
use p2a_simulation::{simulate_architecture, SimulationConfig};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn simulation_applies_service_slug_defaults_and_relation_aware_routing() -> TestResult {
    // CloudFront -> API Gateway -> Bedrock (DataFlow)
    // API Gateway -> CloudWatch (Monitoring) & IAM (Auth) should be skipped when include_control_flow = false.
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_rel_test", title: "Relation Routing" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cf"
          kind: "service"
          label: "CloudFront"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-cloudfront", kind: "service", slug: "amazon-cloudfront" }
        - id: "apigw"
          kind: "service"
          label: "API Gateway"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-api-gateway", kind: "service", slug: "amazon-api-gateway" }
        - id: "cw"
          kind: "service"
          label: "CloudWatch"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:management-tools:amazon-cloudwatch", kind: "service", slug: "amazon-cloudwatch" }
        - id: "iam"
          kind: "service"
          label: "IAM"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:aws-identity-and-access-management", kind: "service", slug: "aws-identity-and-access-management" }
      edges:
        - { id: "e1", from: "cf", to: "apigw", relation: "traffic" }
        - { id: "e2", from: "apigw", to: "cw", relation: "monitoring" }
        - { id: "e3", from: "apigw", to: "iam", relation: "auth" }
"#,
    )?;

    let run_data_only = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 42,
            initial_requests: 100,
            max_events: 10_000,
            include_control_flow: false,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(run_data_only.status, SimulationRunStatus::Succeeded);
    assert_eq!(
        run_data_only.metrics["control_edges_skipped"].as_u64(),
        Some(2)
    );
    // CloudFront default profile has 60% cache_hit_rate_pct!
    assert!(
        run_data_only.metrics["cache_hits"].as_u64().unwrap_or(0) > 20,
        "expected CloudFront default cache profile to register cache hits"
    );

    let run_with_ctrl = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 42,
            initial_requests: 100,
            max_events: 10_000,
            include_control_flow: true,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(
        run_with_ctrl.metrics["control_edges_skipped"].as_u64(),
        Some(0)
    );
    assert!(
        run_with_ctrl.metrics["events_processed"]
            .as_u64()
            .unwrap_or(0)
            > run_data_only.metrics["events_processed"]
                .as_u64()
                .unwrap_or(0)
    );
    Ok(())
}

#[test]
fn simulation_load_curve_rps_and_burst_drive_event_driven_queue_depth_and_drops() -> TestResult {
    // RDS default profile has requests_per_second = 500, queue_max_depth = 64.
    // Sending 200 requests at target_rps = 5000 with burst_multiplier = 2.0 saturates RDS queue & triggers drops.
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_queue_test", title: "Queue Depth" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "rds"
          kind: "database"
          label: "Orders DB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", slug: "amazon-rds" }
"#,
    )?;

    let steady = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 11,
            initial_requests: 150,
            max_events: 10_000,
            target_rps: Some(400.0),
            burst_multiplier: None,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(steady.metrics["queue_drops"].as_u64(), Some(0));

    let burst = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 11,
            initial_requests: 150,
            max_events: 10_000,
            target_rps: Some(5_000.0),
            burst_multiplier: Some(2.0),
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(burst.metrics["effective_rps"].as_f64(), Some(5_000.0));
    let max_q = burst.metrics["max_queue_depth_by_node"]["rds"]
        .as_u64()
        .unwrap_or(0);
    assert!(
        max_q > 0,
        "expected queue depth buildup under 5000 RPS burst on 500 RPS RDS, got {max_q}"
    );
    assert!(
        burst.metrics["queue_drops"].as_u64().unwrap_or(0) > 0,
        "expected queue overflow drops when 150 requests saturate queue_max_depth=64"
    );
    Ok(())
}

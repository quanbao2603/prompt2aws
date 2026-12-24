//! Tests for Simulation v2 upgrades: composite bottleneck scoring, per-node stats,
//! Single-Path vs Fan-Out routing, and non-mutating per-node What-If overrides.

use std::collections::BTreeMap;
use std::error::Error;

use p2a_ports::NeverCancelled;
use p2a_schema::model::NodeSimProfile;
use p2a_schema::{fingerprint_full, parse_yaml};
use p2a_simulation::{simulate_architecture, NodeSimulationStats, RoutingMode, SimulationConfig};

type TestResult = Result<(), Box<dyn Error>>;

fn node_stats(
    run: &p2a_schema::profiles::SimulationRun,
) -> Result<Vec<NodeSimulationStats>, Box<dyn Error>> {
    serde_json::from_value(run.metrics["node_stats"].clone()).map_err(Into::into)
}

#[test]
fn composite_bottleneck_scoring_ranks_stressed_node_over_fast_high_visit_sink() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_bn_test", title: "Bottleneck Ranking" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "entry"
          kind: "actor"
          label: "Entry"
          simulation: { enabled: true, latency_ms: 1.0, cold_start_enabled: false }
        - id: "slow_db"
          kind: "database"
          label: "Slow DB"
          simulation: { enabled: true, latency_ms: 320.0, cold_start_enabled: false }
        - id: "sink_a"
          kind: "service"
          label: "Fast Sink A"
          simulation: { enabled: true, latency_ms: 2.0, cold_start_enabled: false }
        - id: "sink_b"
          kind: "service"
          label: "Fast Sink B"
          simulation: { enabled: true, latency_ms: 2.0, cold_start_enabled: false }
      edges:
        - { id: "e1", from: "entry", to: "slow_db", relation: "traffic" }
        - { id: "e2", from: "slow_db", to: "sink_a", relation: "traffic" }
        - { id: "e3", from: "slow_db", to: "sink_b", relation: "traffic" }
"#,
    )?;
    let run = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 42,
            initial_requests: 60,
            max_events: 10_000,
            routing_mode: RoutingMode::SinglePath,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let bottlenecks: Vec<String> =
        serde_json::from_value(run.metrics["bottleneck_node_ids"].clone())?;
    assert_eq!(bottlenecks.first().map(String::as_str), Some("slow_db"));
    let stats = node_stats(&run)?;
    let slow = stats
        .iter()
        .find(|s| s.node_id == "slow_db")
        .ok_or("missing slow_db stats")?;
    assert!(slow.is_bottleneck);
    assert!(slow.p95_latency_ms >= 300.0);
    assert!(slow.bottleneck_reason.is_some());
    Ok(())
}

#[test]
fn healthy_fast_graph_reports_no_bottlenecks() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_fast_test", title: "Healthy Fast" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "n1"
          kind: "service"
          label: "Fast"
          simulation: { enabled: true, latency_ms: 5.0, cold_start_enabled: false }
"#,
    )?;
    let run = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 42,
            initial_requests: 50,
            max_events: 10_000,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let bottlenecks: Vec<String> =
        serde_json::from_value(run.metrics["bottleneck_node_ids"].clone())?;
    assert!(
        bottlenecks.is_empty(),
        "expected no bottlenecks, got {bottlenecks:?}"
    );
    Ok(())
}

#[test]
fn fan_out_vs_single_path_and_throttled_trace_records() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_route_test", title: "FanOut vs SinglePath" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "gw"
          kind: "service"
          label: "Gateway"
          simulation: { enabled: true, latency_ms: 2.0, cold_start_enabled: false }
        - id: "b1"
          kind: "service"
          label: "Branch 1"
          simulation: { enabled: true, latency_ms: 2.0, concurrency_limit: 1, cold_start_enabled: false }
        - id: "b2"
          kind: "service"
          label: "Branch 2"
          simulation: { enabled: true, latency_ms: 2.0, cold_start_enabled: false }
        - id: "b3"
          kind: "service"
          label: "Branch 3"
          simulation: { enabled: true, latency_ms: 2.0, cold_start_enabled: false }
      edges:
        - { id: "e1", from: "gw", to: "b1", relation: "traffic" }
        - { id: "e2", from: "gw", to: "b2", relation: "traffic" }
        - { id: "e3", from: "gw", to: "b3", relation: "traffic" }
"#,
    )?;
    let fanout = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 7,
            initial_requests: 30,
            max_events: 10_000,
            routing_mode: RoutingMode::FanOut,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let single = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 7,
            initial_requests: 30,
            max_events: 10_000,
            target_rps: Some(2_000.0),
            routing_mode: RoutingMode::SinglePath,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let fan_factor = fanout.metrics["fan_out_factor"].as_f64().unwrap_or(0.0);
    let single_factor = single.metrics["fan_out_factor"].as_f64().unwrap_or(0.0);
    assert!(
        fan_factor > 2.0,
        "expected fan-out factor > 2, got {fan_factor}"
    );
    assert!(
        single_factor < fan_factor,
        "single_path ({single_factor}) should be lower than fan_out ({fan_factor})"
    );
    assert!(single.metrics["throttles"].as_u64().unwrap_or(0) > 0);
    assert!(single
        .traces
        .iter()
        .any(|t| t.get("outcome").and_then(|v| v.as_str()) == Some("throttled")));
    Ok(())
}

#[test]
fn node_overrides_what_if_injects_faults_without_mutating_document() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_whatif_test", title: "What-If" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "api"
          kind: "service"
          label: "API"
          simulation: { enabled: true, latency_ms: 5.0, cold_start_enabled: false }
"#,
    )?;
    let before_fp = fingerprint_full(&doc)?;
    let mut node_overrides = BTreeMap::new();
    node_overrides.insert(
        "api".to_string(),
        NodeSimProfile {
            enabled: Some(true),
            latency_ms: Some(40.0),
            failure_rate_pct: Some(100.0),
            concurrency_limit: None,
            cache_hit_rate_pct: None,
            queue_max_depth: None,
            cold_start_enabled: Some(false),
            requests_per_second: None,
            endpoints: Vec::new(),
        },
    );
    let run = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 42,
            initial_requests: 20,
            max_events: 10_000,
            node_overrides,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(run.metrics["errors"].as_u64(), Some(20));
    let resolved = &run.metrics["resolved_node_profiles"]["api"];
    assert_eq!(resolved["latency_ms"].as_f64(), Some(40.0));
    assert_eq!(resolved["failure_rate_pct"].as_f64(), Some(100.0));
    assert_eq!(fingerprint_full(&doc)?, before_fp);
    Ok(())
}

#[test]
fn queue_overflow_aligns_per_node_throttles_errors_with_global_totals() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_queue_align", title: "Queue Overflow Alignment" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "rds"
          kind: "database"
          label: "Orders DB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", slug: "amazon-rds" }
          simulation: { enabled: true, requests_per_second: 500.0, queue_max_depth: 10, cold_start_enabled: false }
"#,
    )?;
    let run = simulate_architecture(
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
    let stats = node_stats(&run)?;
    let rds = stats
        .iter()
        .find(|s| s.node_id == "rds")
        .ok_or("missing rds stats")?;
    let global_drops = run.metrics["queue_drops"].as_u64().unwrap_or(0);
    let global_throttles = run.metrics["throttles"].as_u64().unwrap_or(0);
    let global_errors = run.metrics["errors"].as_u64().unwrap_or(0);
    assert!(global_drops > 0, "expected queue overflow drops");
    assert_eq!(rds.queue_drops, global_drops);
    assert_eq!(rds.throttles, global_throttles);
    assert_eq!(rds.errors, global_errors);
    assert!(rds.is_bottleneck);
    let reason = rds.bottleneck_reason.as_deref().unwrap_or("");
    assert!(
        reason.contains("queue drops"),
        "expected queue drops in bottleneck_reason, got {reason:?}"
    );
    assert!(
        !reason.contains("throttles") && !reason.contains("errors"),
        "expected deduplicated bottleneck_reason without redundant throttles/errors, got {reason:?}"
    );
    Ok(())
}

#[test]
fn cache_hit_100_pct_records_per_node_step_latency() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_cache_100", title: "Full Cache Hit Latency" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cdn"
          kind: "service"
          label: "Edge CDN"
          simulation: { enabled: true, latency_ms: 8.0, cache_hit_rate_pct: 100.0, cold_start_enabled: false }
"#,
    )?;
    let run = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 42,
            initial_requests: 30,
            max_events: 10_000,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let stats = node_stats(&run)?;
    let cdn = stats
        .iter()
        .find(|s| s.node_id == "cdn")
        .ok_or("missing cdn stats")?;
    assert!(cdn.visits > 0);
    assert_eq!(cdn.cache_hits, cdn.visits);
    assert!(
        cdn.p50_latency_ms >= 8.0,
        "expected p50 >= 8.0 ms on 100% cache hit, got {}",
        cdn.p50_latency_ms
    );
    assert!(
        cdn.p95_latency_ms >= 8.0,
        "expected p95 >= 8.0 ms on 100% cache hit, got {}",
        cdn.p95_latency_ms
    );
    Ok(())
}

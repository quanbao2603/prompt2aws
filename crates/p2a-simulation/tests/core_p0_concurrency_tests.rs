//! Contract tests for `CORE-P0-4`: event-driven concurrency release in `p2a-simulation`.

use p2a_ports::NeverCancelled;
use p2a_schema::model::NodeSimProfile;
use p2a_schema::parse_yaml;
use p2a_schema::profiles::SimulationRunStatus;
use p2a_simulation::{simulate_architecture, SimulationConfig};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn lambda_doc(
    latency_ms: f64,
    concurrency_limit: u32,
) -> Result<p2a_schema::ArchitectureDocument, Box<dyn std::error::Error>> {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_conc_test", title: "Concurrency Release" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - { id: "fn_worker", kind: "service", label: "Lambda Worker" }
"#,
    )?;
    doc.pages[0].topology.nodes[0].simulation = Some(NodeSimProfile {
        enabled: Some(true),
        latency_ms: Some(latency_ms),
        failure_rate_pct: None,
        concurrency_limit: Some(concurrency_limit),
        cache_hit_rate_pct: None,
        queue_max_depth: None,
        cold_start_enabled: Some(false),
        requests_per_second: None,
        endpoints: Vec::new(),
    });
    Ok(doc)
}

#[test]
fn five_hundred_events_under_concurrency_limit_never_leak_slots_or_throttle() -> TestResult {
    // Arrival interval in SimulationRunner is 1_000 us (1.0 ms).
    // With latency_ms = 0.5 ms (+ up to 20% jitter = 0.6 ms < 1.0 ms), each slot releases
    // before the next arrival, so 500 requests with concurrency_limit = 5 MUST have 0 throttles.
    let doc = lambda_doc(0.5, 5)?;
    let run = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 42,
            initial_requests: 500,
            max_events: 10_000,
            ..Default::default()
        },
        &NeverCancelled,
    )?;

    assert_eq!(run.status, SimulationRunStatus::Succeeded);
    assert_eq!(run.metrics["events_processed"].as_u64(), Some(500));
    assert_eq!(run.metrics["throttles"].as_u64(), Some(0));
    assert_eq!(run.metrics["errors"].as_u64(), Some(0));
    Ok(())
}

#[test]
fn burst_exceeding_concurrency_limit_throttles_then_recovers_after_latency() -> TestResult {
    // With latency_ms = 5.0 ms (5_000 us) and 1 ms arrival interval, requests 0..=2 fill limit=3;
    // requests 3..=4 throttle; by t=6ms..7ms slots released at ~5..6ms free up so later requests succeed.
    let doc = lambda_doc(5.0, 3)?;
    let run = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 7,
            initial_requests: 20,
            max_events: 10_000,
            ..Default::default()
        },
        &NeverCancelled,
    )?;

    let throttles = run.metrics["throttles"].as_u64().unwrap_or(0);
    assert!(
        throttles > 0,
        "expected burst throttling when latency > arrival interval"
    );
    assert!(
        throttles < 17,
        "expected slot recovery after latency window rather than permanent throttling, got {throttles}/20 throttles"
    );
    Ok(())
}

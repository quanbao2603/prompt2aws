//! Gate 2 Challenger regression test for multi-hop downstream concurrency release (`CORE-P0-4`, `CORE-P2-3`).

use std::error::Error;

use p2a_ports::NeverCancelled;
use p2a_schema::parse_yaml;
use p2a_schema::profiles::SimulationRunStatus;
use p2a_simulation::{simulate_architecture, SimulationConfig};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn downstream_node_concurrency_release_uses_step_latency_not_upstream_cumulative_latency(
) -> TestResult {
    // `gw` takes 100..120 ms (with up to 20% jitter), then forwards to `db` which takes 5..6 ms
    // with `concurrency_limit: 1`.
    // At `target_rps = 20.0` (50 ms spacing), consecutive arrivals at `db` are at least
    // `50 - 20 = 30 ms` apart, strictly greater than `db`'s max step latency (`6 ms`).
    // Therefore `db` MUST never throttle (`throttles == 0`), even though cumulative latency is >105 ms.
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "sim_multihop_conc", title: "Multi-hop Concurrency Release" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "gw"
          kind: "service"
          label: "Gateway"
          simulation:
            enabled: true
            latency_ms: 100.0
            cold_start_enabled: false
        - id: "db"
          kind: "database"
          label: "DB"
          simulation:
            enabled: true
            latency_ms: 5.0
            concurrency_limit: 1
            cold_start_enabled: false
      edges:
        - id: "e1"
          from: "gw"
          to: "db"
          relation: "traffic"
"#,
    )?;

    let run = simulate_architecture(
        &doc,
        &SimulationConfig {
            seed: 7,
            initial_requests: 20,
            max_events: 10_000,
            target_rps: Some(20.0),
            burst_multiplier: None,
            ..Default::default()
        },
        &NeverCancelled,
    )?;

    assert_eq!(run.status, SimulationRunStatus::Succeeded);
    assert_eq!(
        run.metrics["throttles"].as_u64(),
        Some(0),
        "downstream node held concurrency slot for cumulative upstream latency instead of its own step latency: metrics={:?}",
        run.metrics
    );
    assert_eq!(run.metrics["errors"].as_u64(), Some(0));
    Ok(())
}

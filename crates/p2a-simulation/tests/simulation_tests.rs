//! Tests for `p2a-simulation`: seed determinism, cycle safety, cancellation, and failure sensitivity.

use p2a_ports::{AtomicCancelFlag, NeverCancelled};
use p2a_schema::model::NodeSimProfile;
use p2a_schema::profiles::SimulationRunStatus;
use p2a_schema::{fingerprint_full, parse_yaml};
use p2a_simulation::{simulate_architecture, SimulationConfig};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn simulation_is_deterministic_by_seed_and_never_mutates_document() {
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let before_fp = fingerprint_full(&doc).ok().unwrap_or_default();
    let cfg = SimulationConfig {
        seed: 42,
        initial_requests: 100,
        max_events: 10_000,
        ..Default::default()
    };

    let r1 = simulate_architecture(&doc, &cfg, &NeverCancelled)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let r2 = simulate_architecture(&doc, &cfg, &NeverCancelled)
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert_eq!(r1, r2, "same seed must produce identical SimulationRun");
    assert_eq!(r1.status, SimulationRunStatus::Succeeded);
    assert!(r1.metrics["events_processed"].as_u64().unwrap_or(0) > 0);
    assert_eq!(fingerprint_full(&doc).ok().unwrap_or_default(), before_fp);
}

#[test]
fn simulation_terminates_cleanly_on_cycles_honors_cancellation_and_reflects_failures() {
    // Cyclic graph A -> B -> A must NEVER hang; stops cleanly at max_hop_depth / max_events!
    let cyclic = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cyclic_test", title: "Cyclic" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "a", kind: "service", label: "Service A" }
        - { id: "b", kind: "service", label: "Service B" }
      edges:
        - { id: "e1", from: "a", to: "b" }
        - { id: "e2", from: "b", to: "a" }
"#,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    let run = simulate_architecture(
        &cyclic,
        &SimulationConfig {
            seed: 7,
            initial_requests: 50,
            max_events: 500,
            ..Default::default()
        },
        &NeverCancelled,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(run.metrics["events_processed"].as_u64().unwrap_or(0) <= 500);

    // Cooperative cancellation returns Cancelled immediately.
    let cancel = AtomicCancelFlag::new();
    cancel.cancel();
    let cancelled = simulate_architecture(&cyclic, &SimulationConfig::default(), &cancel)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cancelled.status, SimulationRunStatus::Cancelled);

    // Enabling 50% failure rate increases error count deterministically.
    let mut doc_fail = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc_fail.pages[0].topology.nodes[0].simulation = Some(NodeSimProfile {
        enabled: Some(true),
        latency_ms: Some(80.0),
        failure_rate_pct: Some(50.0),
        concurrency_limit: None,
        cache_hit_rate_pct: None,
        queue_max_depth: None,
        cold_start_enabled: Some(true),
        requests_per_second: None,
        endpoints: Vec::new(),
    });
    let r_fail = simulate_architecture(
        &doc_fail,
        &SimulationConfig {
            seed: 99,
            initial_requests: 80,
            max_events: 10_000,
            ..Default::default()
        },
        &NeverCancelled,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(r_fail.metrics["errors"].as_u64().unwrap_or(0) > 0);
}

#[test]
fn simulation_error_exposes_stable_codes_and_non_retryable_classification() {
    use p2a_simulation::{simulation_error_codes, SimulationError};

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let bad_cfg = simulate_architecture(
        &doc,
        &SimulationConfig {
            max_events: 0,
            ..Default::default()
        },
        &NeverCancelled,
    );
    assert!(matches!(
        bad_cfg,
        Err(SimulationError::InvalidConfig { .. })
    ));
    if let Err(err) = bad_cfg {
        assert_eq!(err.code(), simulation_error_codes::INVALID_CONFIG);
        assert!(!err.is_retryable());
    }

    let bad_page = simulate_architecture(
        &doc,
        &SimulationConfig {
            page_id: Some("does_not_exist".to_string()),
            ..Default::default()
        },
        &NeverCancelled,
    );
    assert!(matches!(
        bad_page,
        Err(SimulationError::PageNotFound { .. })
    ));
    if let Err(err) = bad_page {
        assert_eq!(err.code(), simulation_error_codes::PAGE_NOT_FOUND);
        assert!(!err.is_retryable());
    }

    let internal = SimulationError::Internal {
        message: "test".to_string(),
    };
    assert_eq!(internal.code(), simulation_error_codes::INTERNAL);
    assert!(!internal.is_retryable());
}

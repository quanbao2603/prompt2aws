//! Metrics aggregation, percentile calculation, and `SimulationRun` assembly.

use std::collections::BTreeMap;

use p2a_schema::profiles::{SimulationRun, SimulationRunStatus};

use crate::{SimulationConfig, SIMULATION_ENGINE_VERSION};

/// Raw simulation accumulators collected by the discrete-event engine.
pub(crate) struct SimulationOutcome {
    pub(crate) status: SimulationRunStatus,
    pub(crate) limit_hit: bool,
    pub(crate) events_processed: u64,
    pub(crate) errors_count: u64,
    pub(crate) throttles_count: u64,
    pub(crate) queue_drops_count: u64,
    pub(crate) cache_hits: u64,
    pub(crate) cycle_drops: u64,
    pub(crate) control_edges_skipped: u64,
    pub(crate) completed_latencies_us: Vec<u64>,
    pub(crate) visits_by_node: BTreeMap<String, u64>,
    pub(crate) max_queue_depth_by_node: BTreeMap<String, u32>,
    pub(crate) traces: Vec<serde_json::Value>,
}

/// Immutable provenance metadata attached to a finalized `SimulationRun`.
pub(crate) struct SimulationProvenance {
    pub(crate) run_id: String,
    pub(crate) document_id: String,
    pub(crate) document_revision: u64,
    pub(crate) topology_fingerprint: String,
}

pub(crate) fn finalize_simulation_run(
    config: &SimulationConfig,
    provenance: SimulationProvenance,
    mut outcome: SimulationOutcome,
) -> SimulationRun {
    outcome.completed_latencies_us.sort_unstable();
    let bottlenecks = top_bottlenecks(&outcome.visits_by_node, 3);
    let metrics = build_metrics_map(
        config,
        &provenance.topology_fingerprint,
        &outcome,
        bottlenecks,
    );
    let errors = if outcome.limit_hit {
        vec![format!(
            "simulation stopped cleanly at max_events={}",
            config.max_events
        )]
    } else {
        Vec::new()
    };

    SimulationRun {
        run_id: provenance.run_id,
        document_id: provenance.document_id,
        document_revision: provenance.document_revision,
        mode: config.mode,
        status: outcome.status,
        started_at: "deterministic-sim".to_string(),
        finished_at: Some("deterministic-sim".to_string()),
        metrics,
        traces: outcome.traces,
        errors,
    }
}

fn build_metrics_map(
    config: &SimulationConfig,
    topo_fp: &str,
    outcome: &SimulationOutcome,
    bottlenecks: Vec<String>,
) -> BTreeMap<String, serde_json::Value> {
    let p50_ms = percentile_ms(&outcome.completed_latencies_us, 50);
    let p95_ms = percentile_ms(&outcome.completed_latencies_us, 95);
    let p99_ms = percentile_ms(&outcome.completed_latencies_us, 99);

    let mut metrics = BTreeMap::new();
    metrics.insert(
        "engine_version".to_string(),
        serde_json::json!(SIMULATION_ENGINE_VERSION),
    );
    metrics.insert("seed".to_string(), serde_json::json!(config.seed));
    metrics.insert(
        "topology_fingerprint".to_string(),
        serde_json::json!(topo_fp),
    );
    metrics.insert(
        "events_processed".to_string(),
        serde_json::json!(outcome.events_processed),
    );
    metrics.insert(
        "completed_requests".to_string(),
        serde_json::json!(outcome.completed_latencies_us.len()),
    );
    metrics.insert(
        "errors".to_string(),
        serde_json::json!(outcome.errors_count),
    );
    metrics.insert(
        "throttles".to_string(),
        serde_json::json!(outcome.throttles_count),
    );
    metrics.insert(
        "queue_drops".to_string(),
        serde_json::json!(outcome.queue_drops_count),
    );
    metrics.insert(
        "control_edges_skipped".to_string(),
        serde_json::json!(outcome.control_edges_skipped),
    );
    metrics.insert(
        "effective_rps".to_string(),
        serde_json::json!(config.target_rps.unwrap_or(1_000.0)),
    );
    if !outcome.max_queue_depth_by_node.is_empty() {
        metrics.insert(
            "max_queue_depth_by_node".to_string(),
            serde_json::json!(outcome.max_queue_depth_by_node),
        );
    }
    metrics.insert(
        "cache_hits".to_string(),
        serde_json::json!(outcome.cache_hits),
    );
    metrics.insert(
        "cycle_drops".to_string(),
        serde_json::json!(outcome.cycle_drops),
    );
    metrics.insert(
        "limit_hit".to_string(),
        serde_json::json!(outcome.limit_hit),
    );
    metrics.insert("p50_latency_ms".to_string(), serde_json::json!(p50_ms));
    metrics.insert("p95_latency_ms".to_string(), serde_json::json!(p95_ms));
    metrics.insert("p99_latency_ms".to_string(), serde_json::json!(p99_ms));
    metrics.insert(
        "bottleneck_node_ids".to_string(),
        serde_json::json!(bottlenecks),
    );
    metrics
}

fn top_bottlenecks(visits_by_node: &BTreeMap<String, u64>, limit: usize) -> Vec<String> {
    let mut ranked_nodes: Vec<(&String, &u64)> = visits_by_node.iter().collect();
    ranked_nodes.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    ranked_nodes
        .into_iter()
        .take(limit)
        .map(|(k, _)| k.clone())
        .collect()
}

pub(crate) fn percentile_ms(sorted_us: &[u64], pct: usize) -> f64 {
    if sorted_us.is_empty() {
        return 0.0;
    }
    let idx = ((sorted_us.len() - 1) * pct) / 100;
    ((sorted_us[idx] as f64) / 1000.0 * 100.0).round() / 100.0
}

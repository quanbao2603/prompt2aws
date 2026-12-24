//! Metrics aggregation, composite bottleneck scoring, per-node stats, and `SimulationRun` assembly.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::NodeSimProfile;
use p2a_schema::profiles::{SimulationRun, SimulationRunStatus};
use serde::{Deserialize, Serialize};

use crate::{SimulationConfig, SIMULATION_ENGINE_VERSION};

const MAX_NODE_LATENCY_SAMPLES: usize = 2_048;

/// Bounded per-node statistics computed over all engine visits (independent of the 100-trace sample cap).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeSimulationStats {
    pub node_id: String,
    pub visits: u64,
    pub errors: u64,
    pub throttles: u64,
    pub queue_drops: u64,
    pub cache_hits: u64,
    pub max_queue_depth: u32,
    pub avg_queue_wait_ms: f64,
    pub p50_latency_ms: f64,
    pub p95_latency_ms: f64,
    pub bottleneck_score: f64,
    pub is_bottleneck: bool,
    pub bottleneck_reason: Option<String>,
}

/// Raw per-node accumulator collected inside the discrete-event engine.
#[derive(Debug, Default, Clone)]
pub(crate) struct NodeAccum {
    visits: u64,
    errors: u64,
    throttles: u64,
    queue_drops: u64,
    cache_hits: u64,
    max_queue_depth: u32,
    total_queue_wait_us: u64,
    step_latencies_us: Vec<u64>,
    stride_counter: u64,
}

impl NodeAccum {
    pub(crate) fn record_visit(&mut self) -> u64 {
        self.visits = self.visits.saturating_add(1);
        self.visits
    }

    pub(crate) fn visits(&self) -> u64 {
        self.visits
    }

    pub(crate) fn record_queue_observation(&mut self, observed_depth: u32) {
        self.max_queue_depth = self.max_queue_depth.max(observed_depth);
    }

    pub(crate) fn max_queue_depth(&self) -> u32 {
        self.max_queue_depth
    }

    pub(crate) fn record_queue_drop(&mut self) {
        self.queue_drops = self.queue_drops.saturating_add(1);
        self.throttles = self.throttles.saturating_add(1);
        self.errors = self.errors.saturating_add(1);
    }

    pub(crate) fn record_queue_wait_us(&mut self, wait_us: u64) {
        if wait_us > 0 {
            self.total_queue_wait_us = self.total_queue_wait_us.saturating_add(wait_us);
        }
    }

    pub(crate) fn record_throttle(&mut self) {
        self.throttles = self.throttles.saturating_add(1);
        self.errors = self.errors.saturating_add(1);
    }

    pub(crate) fn record_error(&mut self) {
        self.errors = self.errors.saturating_add(1);
    }

    pub(crate) fn record_cache_hit(&mut self, step_lat_us: u64) {
        self.cache_hits = self.cache_hits.saturating_add(1);
        self.record_step_latency(step_lat_us);
    }

    pub(crate) fn record_step_latency(&mut self, step_lat_us: u64) {
        let n = self.step_latencies_us.len();
        if n < MAX_NODE_LATENCY_SAMPLES {
            self.step_latencies_us.push(step_lat_us);
            self.stride_counter = self.stride_counter.wrapping_add(1);
        } else {
            // Deterministic reservoir stride replacement so long runs stay bounded in memory.
            self.stride_counter = self.stride_counter.wrapping_add(1);
            let span = self.visits.max(1);
            let slot = (self.stride_counter % span) as usize;
            if slot < MAX_NODE_LATENCY_SAMPLES {
                self.step_latencies_us[slot] = step_lat_us;
            }
        }
    }

    fn finalize_stats(&mut self, node_id: &str) -> (NodeSimulationStats, bool) {
        self.step_latencies_us.sort_unstable();
        let p50_ms = percentile_ms(&self.step_latencies_us, 50);
        let p95_ms = percentile_ms(&self.step_latencies_us, 95);
        let visits = self.visits.max(1);
        let avg_q_ms = round2(self.total_queue_wait_us as f64 / 1_000.0 / visits as f64);
        let throttle_pct = (self.throttles as f64 / visits as f64) * 100.0;
        let error_pct = (self.errors as f64 / visits as f64) * 100.0;
        let score = round2(
            throttle_pct * 3.0
                + error_pct * 2.0
                + avg_q_ms * 0.4
                + f64::from(self.max_queue_depth) * 1.2
                + p95_ms * 0.15,
        );
        let mut reasons = Vec::new();
        if self.queue_drops > 0 {
            reasons.push(format!("{} queue drops", self.queue_drops));
        }
        let conc_throttles = self.throttles.saturating_sub(self.queue_drops);
        if conc_throttles > 0 {
            reasons.push(format!("{} throttles", conc_throttles));
        }
        let fault_errors = self.errors.saturating_sub(self.throttles);
        if fault_errors > 0 {
            reasons.push(format!("{} errors", fault_errors));
        }
        if p95_ms >= 100.0 {
            reasons.push(format!("high p95 {:.1} ms", p95_ms));
        } else if avg_q_ms >= 20.0 {
            reasons.push(format!("queue wait {:.1} ms", avg_q_ms));
        }
        let stressed = !reasons.is_empty();
        let reason = if stressed {
            Some(reasons.join(" · "))
        } else {
            None
        };
        (
            NodeSimulationStats {
                node_id: node_id.to_string(),
                visits: self.visits,
                errors: self.errors,
                throttles: self.throttles,
                queue_drops: self.queue_drops,
                cache_hits: self.cache_hits,
                max_queue_depth: self.max_queue_depth,
                avg_queue_wait_ms: avg_q_ms,
                p50_latency_ms: p50_ms,
                p95_latency_ms: p95_ms,
                bottleneck_score: score,
                is_bottleneck: false,
                bottleneck_reason: reason,
            },
            stressed,
        )
    }
}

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
    pub(crate) completed_request_ids: BTreeSet<u32>,
    pub(crate) failed_request_ids: BTreeSet<u32>,
    pub(crate) node_accums: BTreeMap<String, NodeAccum>,
    pub(crate) resolved_node_profiles: BTreeMap<String, NodeSimProfile>,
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
    let (mut node_stats, bottlenecks) = build_node_stats_and_bottlenecks(&mut outcome.node_accums);
    node_stats.sort_by(|a, b| {
        b.bottleneck_score
            .partial_cmp(&a.bottleneck_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.node_id.cmp(&b.node_id))
    });

    let metrics = build_metrics_map(
        config,
        &provenance.topology_fingerprint,
        &outcome,
        node_stats,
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

fn build_node_stats_and_bottlenecks(
    accums: &mut BTreeMap<String, NodeAccum>,
) -> (Vec<NodeSimulationStats>, Vec<String>) {
    struct Candidate {
        stats: NodeSimulationStats,
        stressed: bool,
    }
    let mut candidates: Vec<Candidate> = Vec::with_capacity(accums.len());
    for (node_id, acc) in accums.iter_mut() {
        let (stats, stressed) = acc.finalize_stats(node_id);
        candidates.push(Candidate { stats, stressed });
    }

    let mut stressed_idx: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.stressed)
        .map(|(i, _)| i)
        .collect();
    stressed_idx.sort_by(|&a, &b| {
        candidates[b]
            .stats
            .bottleneck_score
            .partial_cmp(&candidates[a].stats.bottleneck_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                candidates[b]
                    .stats
                    .p95_latency_ms
                    .partial_cmp(&candidates[a].stats.p95_latency_ms)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| candidates[b].stats.visits.cmp(&candidates[a].stats.visits))
            .then_with(|| {
                candidates[a]
                    .stats
                    .node_id
                    .cmp(&candidates[b].stats.node_id)
            })
    });

    let mut bottlenecks = Vec::new();
    for (rank, &idx) in stressed_idx.iter().take(3).enumerate() {
        candidates[idx].stats.is_bottleneck = true;
        if rank == 0 || candidates[idx].stats.bottleneck_score >= 15.0 {
            bottlenecks.push(candidates[idx].stats.node_id.clone());
        }
    }
    let stats = candidates.into_iter().map(|c| c.stats).collect();
    (stats, bottlenecks)
}

fn build_metrics_map(
    config: &SimulationConfig,
    topo_fp: &str,
    outcome: &SimulationOutcome,
    node_stats: Vec<NodeSimulationStats>,
    bottlenecks: Vec<String>,
) -> BTreeMap<String, serde_json::Value> {
    let p50_ms = percentile_ms(&outcome.completed_latencies_us, 50);
    let p95_ms = percentile_ms(&outcome.completed_latencies_us, 95);
    let p99_ms = percentile_ms(&outcome.completed_latencies_us, 99);
    let branch_completions = outcome.completed_latencies_us.len();
    let total_leaf = branch_completions + outcome.errors_count as usize;
    let fan_out_factor = round2(total_leaf as f64 / f64::from(config.initial_requests.max(1)));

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
        "initial_requests".to_string(),
        serde_json::json!(config.initial_requests),
    );
    metrics.insert(
        "routing_mode".to_string(),
        serde_json::json!(config.routing_mode),
    );
    metrics.insert(
        "events_processed".to_string(),
        serde_json::json!(outcome.events_processed),
    );
    metrics.insert(
        "completed_requests".to_string(),
        serde_json::json!(branch_completions),
    );
    metrics.insert(
        "unique_requests_completed".to_string(),
        serde_json::json!(outcome.completed_request_ids.len()),
    );
    metrics.insert(
        "unique_requests_failed".to_string(),
        serde_json::json!(outcome.failed_request_ids.len()),
    );
    metrics.insert(
        "branch_completions".to_string(),
        serde_json::json!(branch_completions),
    );
    metrics.insert(
        "fan_out_factor".to_string(),
        serde_json::json!(fan_out_factor),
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
    let effective_rps = config.target_rps.unwrap_or(1_000.0);
    metrics.insert(
        "effective_rps".to_string(),
        serde_json::json!(effective_rps),
    );
    if let Some(burst) = config.burst_multiplier {
        metrics.insert("burst_multiplier".to_string(), serde_json::json!(burst));
    }
    let max_q_map: BTreeMap<String, u32> = outcome
        .node_accums
        .iter()
        .filter_map(|(k, acc)| {
            let depth = acc.max_queue_depth();
            (depth > 0).then(|| (k.clone(), depth))
        })
        .collect();
    if !max_q_map.is_empty() {
        metrics.insert(
            "max_queue_depth_by_node".to_string(),
            serde_json::json!(max_q_map),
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
    metrics.insert("node_stats".to_string(), serde_json::json!(node_stats));
    metrics.insert(
        "resolved_node_profiles".to_string(),
        serde_json::json!(outcome.resolved_node_profiles),
    );
    metrics
}

pub(crate) fn percentile_ms(sorted_us: &[u64], pct: usize) -> f64 {
    if sorted_us.is_empty() {
        return 0.0;
    }
    let idx = ((sorted_us.len() - 1) * pct) / 100;
    let raw = (sorted_us[idx] as f64) / 1_000.0;
    round2(raw)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

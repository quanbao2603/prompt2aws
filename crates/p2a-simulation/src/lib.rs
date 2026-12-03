//! Pure deterministic, bounded discrete-event simulation engine (`p2a-simulation`, `AGENTS.md` §12).
//!
//! Architectural invariants:
//! - 100% offline & `wasm32-unknown-unknown` clean (no clocks, OS threads, or non-seeded RNG).
//! - Deterministic across native and WASM for the same `(document, seed, config)`.
//! - Hard resource ceilings: `max_events <= 500_000`, `max_hop_depth = 32` (cycle-safe!),
//!   `max_trace_samples = 100`, cooperative `CancellationCheck`.
//! - Produces out-of-document `p2a_schema::profiles::SimulationRun` (never mutates `.p2a.yaml`).

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use p2a_ports::CancellationCheck;
use p2a_schema::profiles::{SimulationMode, SimulationRun, SimulationRunStatus};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument, NodeKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub const SIMULATION_ENGINE_VERSION: &str = "p2a-simulation/1";
pub const DEFAULT_MAX_EVENTS: u64 = 50_000;
pub const HARD_MAX_EVENTS: u64 = 500_000;
pub const MAX_HOP_DEPTH: u16 = 32;
pub const MAX_TRACE_SAMPLES: usize = 100;

#[derive(Debug, Error)]
pub enum SimulationError {
    #[error("[SIM_PAGE_NOT_FOUND] page '{page_id}' not found")]
    PageNotFound { page_id: String },

    #[error("[SIM_INVALID_CONFIG] {reason}")]
    InvalidConfig { reason: String },

    #[error("[SIM_INTERNAL] {message}")]
    Internal { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulationConfig {
    pub page_id: Option<String>,
    pub seed: u64,
    pub initial_requests: u32,
    pub max_events: u64,
    pub mode: SimulationMode,
}

impl Default for SimulationConfig {
    fn default() -> Self {
        Self {
            page_id: None,
            seed: 42,
            initial_requests: 200,
            max_events: DEFAULT_MAX_EVENTS,
            mode: SimulationMode::Pure,
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct SimEvent {
    time_us: u64,
    seq: u64,
    request_id: u32,
    node_id: String,
    hop_depth: u16,
    cumulative_latency_us: u64,
}

impl Ord for SimEvent {
    fn cmp(&self, other: &Self) -> Ordering {
        self.time_us
            .cmp(&other.time_us)
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

impl PartialOrd for SimEvent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Deterministic `xorshift64` PRNG (platform- & WASM-independent).
struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Returns a deterministic float in `[0.0, 100.0)` for percentage checks.
    fn next_pct(&mut self) -> f64 {
        (self.next_u64() % 10_000) as f64 / 100.0
    }
}

/// Runs a deterministic, bounded discrete-event simulation on `doc` without mutating it.
pub fn simulate_architecture(
    doc: &ArchitectureDocument,
    config: &SimulationConfig,
    cancel: &dyn CancellationCheck,
) -> Result<SimulationRun, SimulationError> {
    if config.max_events == 0 || config.max_events > HARD_MAX_EVENTS {
        return Err(SimulationError::InvalidConfig {
            reason: format!("max_events must be in 1..={HARD_MAX_EVENTS}"),
        });
    }
    if config.initial_requests == 0 || config.initial_requests > 50_000 {
        return Err(SimulationError::InvalidConfig {
            reason: "initial_requests must be in 1..=50_000".to_string(),
        });
    }

    let canonical = canonicalize_document(doc);
    let page = match config.page_id.as_deref() {
        Some(pid) => canonical
            .pages
            .iter()
            .find(|p| p.id == pid)
            .ok_or_else(|| SimulationError::PageNotFound {
                page_id: pid.to_string(),
            })?,
        None => canonical
            .pages
            .first()
            .ok_or_else(|| SimulationError::PageNotFound {
                page_id: "<first>".to_string(),
            })?,
    };

    let topo_fp = fingerprint_topology(&canonical).map_err(|e| SimulationError::Internal {
        message: e.to_string(),
    })?;
    let run_id = {
        let mut h = Sha256::new();
        h.update(canonical.meta.id.as_bytes());
        h.update(topo_fp.as_bytes());
        h.update(config.seed.to_le_bytes());
        h.update(config.initial_requests.to_le_bytes());
        format!(
            "sim_{}",
            hex::encode(h.finalize())
                .chars()
                .take(16)
                .collect::<String>()
        )
    };

    let mut outgoing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut node_profiles = BTreeMap::new();
    for node in &page.topology.nodes {
        in_degree.insert(node.id.clone(), 0);
        if let Some(prof) = node.simulation.clone() {
            node_profiles.insert(node.id.clone(), prof);
        }
    }
    if let Some(doc_sim) = canonical.profiles.simulation.as_ref() {
        for (nid, prof) in &doc_sim.node_profiles {
            node_profiles.insert(nid.clone(), prof.clone());
        }
    }
    for edge in &page.topology.edges {
        if in_degree.contains_key(&edge.from) && in_degree.contains_key(&edge.to) {
            outgoing
                .entry(edge.from.clone())
                .or_default()
                .push(edge.to.clone());
            if let Some(deg) = in_degree.get_mut(&edge.to) {
                *deg += 1;
            }
        }
    }

    // Identify entry nodes: explicit Actor/TrafficSource or in-degree == 0 nodes.
    let mut entry_nodes: Vec<String> = page
        .topology
        .nodes
        .iter()
        .filter(|n| {
            matches!(n.kind, NodeKind::Actor | NodeKind::TrafficSource)
                || in_degree.get(&n.id).copied().unwrap_or(0) == 0
        })
        .map(|n| n.id.clone())
        .collect();
    if entry_nodes.is_empty() {
        if let Some(first) = page.topology.nodes.first() {
            entry_nodes.push(first.id.clone());
        }
    }

    let mut heap: BinaryHeap<Reverse<SimEvent>> = BinaryHeap::new();
    let mut seq: u64 = 0;
    for req_idx in 0..config.initial_requests {
        let entry = &entry_nodes[(req_idx as usize) % entry_nodes.len()];
        seq += 1;
        heap.push(Reverse(SimEvent {
            time_us: u64::from(req_idx).saturating_mul(1_000),
            seq,
            request_id: req_idx,
            node_id: entry.clone(),
            hop_depth: 0,
            cumulative_latency_us: 0,
        }));
    }

    let mut rng = XorShift64::new(config.seed);
    let mut events_processed: u64 = 0;
    let mut errors_count: u64 = 0;
    let mut throttles_count: u64 = 0;
    let mut cache_hits: u64 = 0;
    let mut cycle_drops: u64 = 0;
    let mut completed_latencies_us: Vec<u64> = Vec::new();
    let mut visits_by_node: BTreeMap<String, u64> = BTreeMap::new();
    let mut active_concurrency: BTreeMap<String, u32> = BTreeMap::new();
    let mut traces: Vec<serde_json::Value> = Vec::new();
    let mut status = SimulationRunStatus::Succeeded;
    let mut limit_hit = false;

    while let Some(Reverse(ev)) = heap.pop() {
        if cancel.is_cancelled() {
            status = SimulationRunStatus::Cancelled;
            break;
        }
        if events_processed >= config.max_events {
            limit_hit = true;
            break;
        }
        events_processed += 1;

        if ev.hop_depth >= MAX_HOP_DEPTH {
            cycle_drops += 1;
            continue;
        }

        *visits_by_node.entry(ev.node_id.clone()).or_insert(0) += 1;
        let prof = node_profiles.get(&ev.node_id);

        let base_lat_ms = prof.and_then(|p| p.latency_ms).unwrap_or(12.0).max(0.1);
        let cold_start_ms = if prof.and_then(|p| p.cold_start_enabled).unwrap_or(false)
            && visits_by_node.get(&ev.node_id).copied().unwrap_or(0) <= 2
        {
            120.0
        } else {
            0.0
        };
        let jitter_pct = (rng.next_u64() % 21) as f64 / 100.0; // 0..20% deterministic jitter
        let step_lat_us = ((base_lat_ms + cold_start_ms) * (1.0 + jitter_pct) * 1000.0) as u64;
        let total_lat_us = ev.cumulative_latency_us.saturating_add(step_lat_us);

        // Concurrency throttle check
        if let Some(limit) = prof.and_then(|p| p.concurrency_limit) {
            let cur = active_concurrency.entry(ev.node_id.clone()).or_insert(0);
            *cur = cur.saturating_add(1);
            if *cur > limit {
                throttles_count += 1;
                errors_count += 1;
                *cur = cur.saturating_sub(1);
                continue;
            }
            // Release concurrency slot after simulated execution window.
            if *cur > 0 && events_processed.is_multiple_of(3) {
                *cur = cur.saturating_sub(1);
            }
        }

        // Failure rate check
        let fail_pct = prof.and_then(|p| p.failure_rate_pct).unwrap_or(0.0);
        if fail_pct > 0.0 && rng.next_pct() < fail_pct {
            errors_count += 1;
            if traces.len() < MAX_TRACE_SAMPLES {
                traces.push(serde_json::json!({
                    "request_id": ev.request_id,
                    "node_id": ev.node_id,
                    "hop": ev.hop_depth,
                    "outcome": "error",
                    "latency_ms": (total_lat_us as f64) / 1000.0
                }));
            }
            continue;
        }

        // Cache hit short-circuit check
        let cache_pct = prof.and_then(|p| p.cache_hit_rate_pct).unwrap_or(0.0);
        if cache_pct > 0.0 && rng.next_pct() < cache_pct {
            cache_hits += 1;
            completed_latencies_us.push(total_lat_us);
            continue;
        }

        let next_hops = outgoing.get(&ev.node_id).map(Vec::as_slice).unwrap_or(&[]);
        if next_hops.is_empty() {
            completed_latencies_us.push(total_lat_us);
            if traces.len() < MAX_TRACE_SAMPLES {
                traces.push(serde_json::json!({
                    "request_id": ev.request_id,
                    "node_id": ev.node_id,
                    "hop": ev.hop_depth,
                    "outcome": "ok",
                    "latency_ms": (total_lat_us as f64) / 1000.0
                }));
            }
        } else {
            let mut visited_targets: BTreeSet<&str> = BTreeSet::new();
            for next in next_hops {
                if !visited_targets.insert(next.as_str()) {
                    continue;
                }
                seq += 1;
                heap.push(Reverse(SimEvent {
                    time_us: ev.time_us.saturating_add(step_lat_us),
                    seq,
                    request_id: ev.request_id,
                    node_id: next.clone(),
                    hop_depth: ev.hop_depth.saturating_add(1),
                    cumulative_latency_us: total_lat_us,
                }));
            }
        }
    }

    completed_latencies_us.sort_unstable();
    let p50_ms = percentile_ms(&completed_latencies_us, 50);
    let p95_ms = percentile_ms(&completed_latencies_us, 95);
    let p99_ms = percentile_ms(&completed_latencies_us, 99);

    let mut ranked_nodes: Vec<(&String, &u64)> = visits_by_node.iter().collect();
    ranked_nodes.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    let bottlenecks: Vec<String> = ranked_nodes
        .into_iter()
        .take(3)
        .map(|(k, _)| k.clone())
        .collect();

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
        serde_json::json!(events_processed),
    );
    metrics.insert(
        "completed_requests".to_string(),
        serde_json::json!(completed_latencies_us.len()),
    );
    metrics.insert("errors".to_string(), serde_json::json!(errors_count));
    metrics.insert("throttles".to_string(), serde_json::json!(throttles_count));
    metrics.insert("cache_hits".to_string(), serde_json::json!(cache_hits));
    metrics.insert("cycle_drops".to_string(), serde_json::json!(cycle_drops));
    metrics.insert("limit_hit".to_string(), serde_json::json!(limit_hit));
    metrics.insert("p50_latency_ms".to_string(), serde_json::json!(p50_ms));
    metrics.insert("p95_latency_ms".to_string(), serde_json::json!(p95_ms));
    metrics.insert("p99_latency_ms".to_string(), serde_json::json!(p99_ms));
    metrics.insert(
        "bottleneck_node_ids".to_string(),
        serde_json::json!(bottlenecks),
    );

    Ok(SimulationRun {
        run_id,
        document_id: canonical.meta.id,
        document_revision: canonical.document_revision,
        mode: config.mode,
        status,
        started_at: "deterministic-sim".to_string(),
        finished_at: Some("deterministic-sim".to_string()),
        metrics,
        traces,
        errors: if limit_hit {
            vec![format!(
                "simulation stopped cleanly at max_events={}",
                config.max_events
            )]
        } else {
            Vec::new()
        },
    })
}

fn percentile_ms(sorted_us: &[u64], pct: usize) -> f64 {
    if sorted_us.is_empty() {
        return 0.0;
    }
    let idx = ((sorted_us.len() - 1) * pct) / 100;
    ((sorted_us[idx] as f64) / 1000.0 * 100.0).round() / 100.0
}

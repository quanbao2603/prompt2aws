//! Deterministic discrete-event simulation engine.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use p2a_ports::CancellationCheck;
use p2a_schema::model::{ArchitecturePage, NodeSimProfile};
use p2a_schema::profiles::{SimulationRun, SimulationRunStatus};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument, NodeKind};
use sha2::{Digest, Sha256};

use crate::error::SimulationError;
use crate::metrics::{finalize_simulation_run, SimulationOutcome, SimulationProvenance};
use crate::{SimulationConfig, HARD_MAX_EVENTS, MAX_HOP_DEPTH, MAX_TRACE_SAMPLES};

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

struct SimulationGraph {
    outgoing: BTreeMap<String, Vec<String>>,
    node_profiles: BTreeMap<String, NodeSimProfile>,
    entry_nodes: Vec<String>,
}

struct SimulationRunner<'a> {
    graph: &'a SimulationGraph,
    config: &'a SimulationConfig,
    rng: XorShift64,
    heap: BinaryHeap<Reverse<SimEvent>>,
    seq: u64,
    active_concurrency: BTreeMap<String, u32>,
    outcome: SimulationOutcome,
}

/// Runs a deterministic, bounded discrete-event simulation on `doc` without mutating it.
pub fn simulate_architecture(
    doc: &ArchitectureDocument,
    config: &SimulationConfig,
    cancel: &dyn CancellationCheck,
) -> Result<SimulationRun, SimulationError> {
    validate_config(config)?;

    let canonical = canonicalize_document(doc);
    let page = resolve_page(&canonical, config.page_id.as_deref())?;
    let topo_fp = fingerprint_topology(&canonical).map_err(|e| SimulationError::Internal {
        message: e.to_string(),
    })?;
    let run_id = compute_run_id(&canonical.meta.id, &topo_fp, config);

    let graph = build_simulation_graph(&canonical, page);
    let mut runner = SimulationRunner::new(&graph, config);
    runner.seed_initial_requests();
    runner.run_until_done(cancel);

    let provenance = SimulationProvenance {
        run_id,
        document_id: canonical.meta.id,
        document_revision: canonical.document_revision,
        topology_fingerprint: topo_fp,
    };
    Ok(finalize_simulation_run(config, provenance, runner.outcome))
}

fn validate_config(config: &SimulationConfig) -> Result<(), SimulationError> {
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
    Ok(())
}

fn resolve_page<'a>(
    canonical: &'a ArchitectureDocument,
    page_id: Option<&str>,
) -> Result<&'a ArchitecturePage, SimulationError> {
    match page_id {
        Some(pid) => canonical.pages.iter().find(|p| p.id == pid).ok_or_else(|| {
            SimulationError::PageNotFound {
                page_id: pid.to_string(),
            }
        }),
        None => canonical
            .pages
            .first()
            .ok_or_else(|| SimulationError::PageNotFound {
                page_id: "<first>".to_string(),
            }),
    }
}

fn compute_run_id(doc_id: &str, topo_fp: &str, config: &SimulationConfig) -> String {
    let mut h = Sha256::new();
    h.update(doc_id.as_bytes());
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
}

fn build_simulation_graph(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
) -> SimulationGraph {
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

    SimulationGraph {
        outgoing,
        node_profiles,
        entry_nodes,
    }
}

impl<'a> SimulationRunner<'a> {
    fn new(graph: &'a SimulationGraph, config: &'a SimulationConfig) -> Self {
        Self {
            graph,
            config,
            rng: XorShift64::new(config.seed),
            heap: BinaryHeap::new(),
            seq: 0,
            active_concurrency: BTreeMap::new(),
            outcome: SimulationOutcome {
                status: SimulationRunStatus::Succeeded,
                limit_hit: false,
                events_processed: 0,
                errors_count: 0,
                throttles_count: 0,
                cache_hits: 0,
                cycle_drops: 0,
                completed_latencies_us: Vec::new(),
                visits_by_node: BTreeMap::new(),
                traces: Vec::new(),
            },
        }
    }

    fn seed_initial_requests(&mut self) {
        if self.graph.entry_nodes.is_empty() {
            return;
        }
        for req_idx in 0..self.config.initial_requests {
            let entry = &self.graph.entry_nodes[(req_idx as usize) % self.graph.entry_nodes.len()];
            self.seq += 1;
            self.heap.push(Reverse(SimEvent {
                time_us: u64::from(req_idx).saturating_mul(1_000),
                seq: self.seq,
                request_id: req_idx,
                node_id: entry.clone(),
                hop_depth: 0,
                cumulative_latency_us: 0,
            }));
        }
    }

    fn run_until_done(&mut self, cancel: &dyn CancellationCheck) {
        while let Some(Reverse(ev)) = self.heap.pop() {
            if cancel.is_cancelled() {
                self.outcome.status = SimulationRunStatus::Cancelled;
                break;
            }
            if self.outcome.events_processed >= self.config.max_events {
                self.outcome.limit_hit = true;
                break;
            }
            self.outcome.events_processed += 1;
            self.process_event(ev);
        }
    }

    fn process_event(&mut self, ev: SimEvent) {
        if ev.hop_depth >= MAX_HOP_DEPTH {
            self.outcome.cycle_drops += 1;
            return;
        }

        let visits = self
            .outcome
            .visits_by_node
            .entry(ev.node_id.clone())
            .or_insert(0);
        *visits += 1;
        let visit_count = *visits;

        let prof = self.graph.node_profiles.get(&ev.node_id);
        let step_lat_us = self.compute_step_latency_us(prof, visit_count);
        let total_lat_us = ev.cumulative_latency_us.saturating_add(step_lat_us);

        if self.check_concurrency_throttled(&ev.node_id, prof) {
            return;
        }
        if self.check_failure(&ev, prof, total_lat_us) {
            return;
        }
        if self.check_cache_hit(prof, total_lat_us) {
            return;
        }

        self.route_or_complete(ev, step_lat_us, total_lat_us);
    }

    fn compute_step_latency_us(&mut self, prof: Option<&NodeSimProfile>, visits: u64) -> u64 {
        let base_lat_ms = prof.and_then(|p| p.latency_ms).unwrap_or(12.0).max(0.1);
        let cold_start_ms =
            if prof.and_then(|p| p.cold_start_enabled).unwrap_or(false) && visits <= 2 {
                120.0
            } else {
                0.0
            };
        let jitter_pct = (self.rng.next_u64() % 21) as f64 / 100.0; // 0..20% deterministic jitter
        ((base_lat_ms + cold_start_ms) * (1.0 + jitter_pct) * 1000.0) as u64
    }

    fn check_concurrency_throttled(
        &mut self,
        node_id: &str,
        prof: Option<&NodeSimProfile>,
    ) -> bool {
        let Some(limit) = prof.and_then(|p| p.concurrency_limit) else {
            return false;
        };
        let cur = self
            .active_concurrency
            .entry(node_id.to_string())
            .or_insert(0);
        *cur = cur.saturating_add(1);
        if *cur > limit {
            self.outcome.throttles_count += 1;
            self.outcome.errors_count += 1;
            *cur = cur.saturating_sub(1);
            return true;
        }
        // Release concurrency slot after simulated execution window.
        if *cur > 0 && self.outcome.events_processed.is_multiple_of(3) {
            *cur = cur.saturating_sub(1);
        }
        false
    }

    fn check_failure(
        &mut self,
        ev: &SimEvent,
        prof: Option<&NodeSimProfile>,
        total_lat_us: u64,
    ) -> bool {
        let fail_pct = prof.and_then(|p| p.failure_rate_pct).unwrap_or(0.0);
        if fail_pct > 0.0 && self.rng.next_pct() < fail_pct {
            self.outcome.errors_count += 1;
            self.push_trace(ev, "error", total_lat_us);
            return true;
        }
        false
    }

    fn check_cache_hit(&mut self, prof: Option<&NodeSimProfile>, total_lat_us: u64) -> bool {
        let cache_pct = prof.and_then(|p| p.cache_hit_rate_pct).unwrap_or(0.0);
        if cache_pct > 0.0 && self.rng.next_pct() < cache_pct {
            self.outcome.cache_hits += 1;
            self.outcome.completed_latencies_us.push(total_lat_us);
            return true;
        }
        false
    }

    fn route_or_complete(&mut self, ev: SimEvent, step_lat_us: u64, total_lat_us: u64) {
        let next_hops = self
            .graph
            .outgoing
            .get(&ev.node_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if next_hops.is_empty() {
            self.outcome.completed_latencies_us.push(total_lat_us);
            self.push_trace(&ev, "ok", total_lat_us);
            return;
        }

        let mut visited_targets: BTreeSet<&str> = BTreeSet::new();
        for next in next_hops {
            if !visited_targets.insert(next.as_str()) {
                continue;
            }
            self.seq += 1;
            self.heap.push(Reverse(SimEvent {
                time_us: ev.time_us.saturating_add(step_lat_us),
                seq: self.seq,
                request_id: ev.request_id,
                node_id: next.clone(),
                hop_depth: ev.hop_depth.saturating_add(1),
                cumulative_latency_us: total_lat_us,
            }));
        }
    }

    fn push_trace(&mut self, ev: &SimEvent, outcome: &str, total_lat_us: u64) {
        if self.outcome.traces.len() < MAX_TRACE_SAMPLES {
            self.outcome.traces.push(serde_json::json!({
                "request_id": ev.request_id,
                "node_id": ev.node_id,
                "hop": ev.hop_depth,
                "outcome": outcome,
                "latency_ms": (total_lat_us as f64) / 1000.0
            }));
        }
    }
}

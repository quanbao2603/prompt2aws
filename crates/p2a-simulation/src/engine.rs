//! Deterministic discrete-event simulation engine (`CORE-P2-3`).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use p2a_catalog::CatalogRegistry;
use p2a_ports::CancellationCheck;
use p2a_schema::model::NodeSimProfile;
use p2a_schema::profiles::{SimulationRun, SimulationRunStatus};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};

use crate::error::SimulationError;
use crate::metrics::{finalize_simulation_run, SimulationOutcome, SimulationProvenance};
use crate::profiles::{baseline_catalog, SimulationProfileRegistry};
use crate::routing::{build_simulation_graph, SimulationGraph};
use crate::runner_support::{compute_run_id, resolve_page, validate_config, SimEvent, XorShift64};
use crate::{SimulationConfig, MAX_HOP_DEPTH, MAX_TRACE_SAMPLES};

struct SimulationRunner<'a> {
    graph: &'a SimulationGraph,
    config: &'a SimulationConfig,
    rng: XorShift64,
    heap: BinaryHeap<Reverse<SimEvent>>,
    release_heap: BinaryHeap<Reverse<(u64, String)>>,
    queue_release_heap: BinaryHeap<Reverse<(u64, String)>>,
    seq: u64,
    active_concurrency: BTreeMap<String, u32>,
    active_queue_depth: BTreeMap<String, u32>,
    node_next_free_us: BTreeMap<String, u64>,
    outcome: SimulationOutcome,
}

/// Runs a deterministic, bounded discrete-event simulation using the baseline embedded [`CatalogRegistry`].
pub fn simulate_architecture(
    doc: &ArchitectureDocument,
    config: &SimulationConfig,
    cancel: &dyn CancellationCheck,
) -> Result<SimulationRun, SimulationError> {
    let catalog = baseline_catalog()?;
    simulate_architecture_with_catalog(doc, config, catalog, cancel)
}

/// Runs a deterministic, bounded discrete-event simulation driven by an injected [`CatalogRegistry`] (`S3-1`).
pub fn simulate_architecture_with_catalog(
    doc: &ArchitectureDocument,
    config: &SimulationConfig,
    catalog: &CatalogRegistry,
    cancel: &dyn CancellationCheck,
) -> Result<SimulationRun, SimulationError> {
    let profiles = SimulationProfileRegistry::from_catalog(catalog);
    simulate_architecture_inner(doc, config, &profiles, Some(catalog), cancel)
}

/// Runs a deterministic, bounded discrete-event simulation using a custom [`SimulationProfileRegistry`] (`S3-3`).
pub fn simulate_architecture_with_registry(
    doc: &ArchitectureDocument,
    config: &SimulationConfig,
    profiles: &SimulationProfileRegistry,
    cancel: &dyn CancellationCheck,
) -> Result<SimulationRun, SimulationError> {
    simulate_architecture_inner(doc, config, profiles, None, cancel)
}

fn simulate_architecture_inner(
    doc: &ArchitectureDocument,
    config: &SimulationConfig,
    profiles: &SimulationProfileRegistry,
    catalog: Option<&CatalogRegistry>,
    cancel: &dyn CancellationCheck,
) -> Result<SimulationRun, SimulationError> {
    validate_config(config)?;

    let canonical = canonicalize_document(doc);
    let page = resolve_page(&canonical, config.page_id.as_deref())?;
    let topo_fp = fingerprint_topology(&canonical).map_err(|e| SimulationError::Internal {
        message: e.to_string(),
    })?;
    let run_id = compute_run_id(&canonical.meta.id, &topo_fp, config);

    let graph = build_simulation_graph(
        &canonical,
        page,
        config.include_control_flow,
        profiles,
        catalog,
    );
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

impl<'a> SimulationRunner<'a> {
    fn new(graph: &'a SimulationGraph, config: &'a SimulationConfig) -> Self {
        Self {
            graph,
            config,
            rng: XorShift64::new(config.seed),
            heap: BinaryHeap::new(),
            release_heap: BinaryHeap::new(),
            queue_release_heap: BinaryHeap::new(),
            seq: 0,
            active_concurrency: BTreeMap::new(),
            active_queue_depth: BTreeMap::new(),
            node_next_free_us: BTreeMap::new(),
            outcome: SimulationOutcome {
                status: SimulationRunStatus::Succeeded,
                limit_hit: false,
                events_processed: 0,
                errors_count: 0,
                throttles_count: 0,
                queue_drops_count: 0,
                cache_hits: 0,
                cycle_drops: 0,
                control_edges_skipped: graph.control_edges_skipped,
                completed_latencies_us: Vec::new(),
                visits_by_node: BTreeMap::new(),
                max_queue_depth_by_node: BTreeMap::new(),
                traces: Vec::new(),
            },
        }
    }

    fn seed_initial_requests(&mut self) {
        if self.graph.entry_nodes.is_empty() {
            return;
        }
        let base_interval_us = self
            .config
            .target_rps
            .map(|rps| (1_000_000.0 / rps).round().max(1.0) as u64)
            .unwrap_or(1_000);
        let burst_mult = self.config.burst_multiplier.unwrap_or(1.0);
        let total = self.config.initial_requests;
        let burst_start = total / 4;
        let burst_end = total / 2;

        let mut arrival_us = 0u64;
        for req_idx in 0..total {
            let entry = &self.graph.entry_nodes[(req_idx as usize) % self.graph.entry_nodes.len()];
            self.seq += 1;
            self.heap.push(Reverse(SimEvent {
                time_us: arrival_us,
                seq: self.seq,
                request_id: req_idx,
                node_id: entry.clone(),
                hop_depth: 0,
                cumulative_latency_us: 0,
            }));
            let step_us = if burst_mult > 1.0 && req_idx >= burst_start && req_idx < burst_end {
                ((base_interval_us as f64) / burst_mult).round().max(1.0) as u64
            } else {
                base_interval_us
            };
            arrival_us = arrival_us.saturating_add(step_us);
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
            self.drain_releases(ev.time_us);
            self.process_event(ev);
        }
        if self.outcome.status == SimulationRunStatus::Succeeded && !self.outcome.limit_hit {
            self.drain_releases(u64::MAX);
        }
    }

    fn drain_releases(&mut self, up_to_time_us: u64) {
        while self
            .release_heap
            .peek()
            .is_some_and(|Reverse((t, _))| *t <= up_to_time_us)
        {
            if let Some(Reverse((_, node_id))) = self.release_heap.pop() {
                if let Some(cur) = self.active_concurrency.get_mut(&node_id) {
                    *cur = cur.saturating_sub(1);
                }
            }
        }
        while self
            .queue_release_heap
            .peek()
            .is_some_and(|Reverse((t, _))| *t <= up_to_time_us)
        {
            if let Some(Reverse((_, node_id))) = self.queue_release_heap.pop() {
                if let Some(cur) = self.active_queue_depth.get_mut(&node_id) {
                    *cur = cur.saturating_sub(1);
                }
            }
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
        let base_step_us = self.compute_step_latency_us(prof, visit_count);
        let Some(queue_wait_us) = self.apply_throughput_and_queue(ev.time_us, &ev.node_id, prof)
        else {
            self.outcome.queue_drops_count += 1;
            self.outcome.throttles_count += 1;
            self.outcome.errors_count += 1;
            self.push_trace(&ev, "queue_overflow", ev.cumulative_latency_us);
            return;
        };
        let step_lat_us = base_step_us.saturating_add(queue_wait_us);
        let total_lat_us = ev.cumulative_latency_us.saturating_add(step_lat_us);

        if self.check_concurrency_throttled(ev.time_us, &ev.node_id, prof, step_lat_us) {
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
        let jitter_pct = (self.rng.next_u64() % 21) as f64 / 100.0;
        ((base_lat_ms + cold_start_ms) * (1.0 + jitter_pct) * 1000.0) as u64
    }

    /// Models event-driven queue buildup & overflow when arrival rate exceeds `requests_per_second`.
    /// Returns `None` if `queue_max_depth` is exceeded (caller counts queue drop/throttle).
    fn apply_throughput_and_queue(
        &mut self,
        ev_time_us: u64,
        node_id: &str,
        prof: Option<&NodeSimProfile>,
    ) -> Option<u64> {
        let Some(rps) = prof
            .and_then(|p| p.requests_per_second)
            .filter(|r| *r > 0.0)
        else {
            return Some(0);
        };
        let service_us = (1_000_000.0 / rps).round().max(1.0) as u64;
        let next_free = self
            .node_next_free_us
            .entry(node_id.to_string())
            .or_insert(0);
        let wait_us = next_free.saturating_sub(ev_time_us);
        let start_us = (*next_free).max(ev_time_us);
        if wait_us > 0 {
            if let Some(qmax) = prof.and_then(|p| p.queue_max_depth) {
                let q_cur = self
                    .active_queue_depth
                    .entry(node_id.to_string())
                    .or_insert(0);
                if *q_cur >= qmax {
                    return None;
                }
                *q_cur = q_cur.saturating_add(1);
                let max_obs = self
                    .outcome
                    .max_queue_depth_by_node
                    .entry(node_id.to_string())
                    .or_insert(0);
                *max_obs = (*max_obs).max(*q_cur);
                self.queue_release_heap
                    .push(Reverse((start_us, node_id.to_string())));
            }
        }
        *next_free = start_us.saturating_add(service_us);
        Some(wait_us)
    }

    fn check_concurrency_throttled(
        &mut self,
        ev_time_us: u64,
        node_id: &str,
        prof: Option<&NodeSimProfile>,
        step_lat_us: u64,
    ) -> bool {
        let Some(limit) = prof.and_then(|p| p.concurrency_limit) else {
            return false;
        };
        let cur = self
            .active_concurrency
            .entry(node_id.to_string())
            .or_insert(0);
        if *cur >= limit {
            self.outcome.throttles_count += 1;
            self.outcome.errors_count += 1;
            return true;
        }
        *cur = cur.saturating_add(1);
        let release_time_us = ev_time_us.saturating_add(step_lat_us.max(1));
        self.release_heap
            .push(Reverse((release_time_us, node_id.to_string())));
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

#[cfg(test)]
mod tests {
    use super::*;
    use p2a_ports::NeverCancelled;
    use p2a_schema::parse_yaml;

    #[test]
    fn active_concurrency_drains_to_zero_after_completion() -> Result<(), Box<dyn std::error::Error>>
    {
        let doc = parse_yaml("schema_version: 1\nmeta: { id: 'd', title: 'D' }\npages: [{ id: 'p', name: 'P', topology: { nodes: [{ id: 'n', kind: 'service', label: 'N', simulation: { enabled: true, latency_ms: 0.5, concurrency_limit: 5, cold_start_enabled: false } }] } }]")?;
        let can = canonicalize_document(&doc);
        let cfg = SimulationConfig::default();
        let profiles = SimulationProfileRegistry::new();
        let graph = build_simulation_graph(
            &can,
            &can.pages[0],
            cfg.include_control_flow,
            &profiles,
            None,
        );
        let mut runner = SimulationRunner::new(&graph, &cfg);
        runner.seed_initial_requests();
        runner.run_until_done(&NeverCancelled);
        assert_eq!(runner.outcome.throttles_count, 0);
        assert!(runner.active_concurrency.values().all(|&c| c == 0));
        assert!(runner.active_queue_depth.values().all(|&q| q == 0));
        Ok(())
    }
}

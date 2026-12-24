//! Per-node concurrency, throughput/queue, and release-event accounting for simulation (`CORE-P2-3`).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use p2a_schema::model::NodeSimProfile;

/// Tracks active concurrency slots, queued requests, per-node throughput scheduling, and
/// release events drained as simulated time advances.
pub(crate) struct NodeCapacityState {
    pub(crate) release_heap: BinaryHeap<Reverse<(u64, String)>>,
    pub(crate) queue_release_heap: BinaryHeap<Reverse<(u64, String)>>,
    pub(crate) active_concurrency: BTreeMap<String, u32>,
    pub(crate) active_queue_depth: BTreeMap<String, u32>,
    pub(crate) node_next_free_us: BTreeMap<String, u64>,
}

impl NodeCapacityState {
    pub(crate) fn new() -> Self {
        Self {
            release_heap: BinaryHeap::new(),
            queue_release_heap: BinaryHeap::new(),
            active_concurrency: BTreeMap::new(),
            active_queue_depth: BTreeMap::new(),
            node_next_free_us: BTreeMap::new(),
        }
    }

    /// Releases concurrency and queue slots whose scheduled release time is `<= up_to_time_us`.
    pub(crate) fn drain_releases(&mut self, up_to_time_us: u64) {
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

    /// Models event-driven queue buildup & overflow when arrival rate exceeds `requests_per_second`.
    /// Returns `None` if `queue_max_depth` is exceeded (caller counts queue drop/throttle).
    pub(crate) fn apply_throughput_and_queue(
        &mut self,
        ev_time_us: u64,
        node_id: &str,
        prof: Option<&NodeSimProfile>,
        on_queue_depth: &mut dyn FnMut(u32),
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
                on_queue_depth(*q_cur);
                self.queue_release_heap
                    .push(Reverse((start_us, node_id.to_string())));
            }
        }
        *next_free = start_us.saturating_add(service_us);
        Some(wait_us)
    }

    /// Acquires a concurrency slot for `node_id` if below `limit`, scheduling its release at
    /// `ev_time_us + step_lat_us`. Returns `true` when throttled (limit reached).
    pub(crate) fn try_acquire_concurrency(
        &mut self,
        node_id: &str,
        ev_time_us: u64,
        step_lat_us: u64,
        limit: u32,
    ) -> bool {
        let cur = self
            .active_concurrency
            .entry(node_id.to_string())
            .or_insert(0);
        if *cur >= limit {
            return true;
        }
        *cur = cur.saturating_add(1);
        let release_time_us = ev_time_us.saturating_add(step_lat_us.max(1));
        self.release_heap
            .push(Reverse((release_time_us, node_id.to_string())));
        false
    }
}

//! Deterministic PRNG, config validation, and run ID hashing for `p2a-simulation` (`CORE-P2-3`).

use std::cmp::Ordering;

use p2a_schema::model::ArchitecturePage;
use p2a_schema::ArchitectureDocument;
use sha2::{Digest, Sha256};

use crate::error::SimulationError;
use crate::{SimulationConfig, HARD_MAX_EVENTS};

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct SimEvent {
    pub(crate) time_us: u64,
    pub(crate) seq: u64,
    pub(crate) request_id: u32,
    pub(crate) node_id: String,
    pub(crate) hop_depth: u16,
    pub(crate) cumulative_latency_us: u64,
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

/// Deterministic `xorshift64` PRNG (platform-independent).
pub(crate) struct XorShift64(u64);

impl XorShift64 {
    pub(crate) fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        })
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Returns a deterministic float in `[0.0, 100.0)` for percentage checks.
    pub(crate) fn next_pct(&mut self) -> f64 {
        (self.next_u64() % 10_000) as f64 / 100.0
    }
}

pub(crate) fn validate_config(config: &SimulationConfig) -> Result<(), SimulationError> {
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
    if let Some(rps) = config.target_rps {
        if !rps.is_finite() || rps <= 0.0 || rps > 1_000_000.0 {
            return Err(SimulationError::InvalidConfig {
                reason: "target_rps must be finite in (0.0, 1_000_000.0]".to_string(),
            });
        }
    }
    if let Some(burst) = config.burst_multiplier {
        if !burst.is_finite() || !(1.0..=100.0).contains(&burst) {
            return Err(SimulationError::InvalidConfig {
                reason: "burst_multiplier must be finite in [1.0, 100.0]".to_string(),
            });
        }
    }
    if config.node_overrides.len() > 128 {
        return Err(SimulationError::InvalidConfig {
            reason: "node_overrides must contain at most 128 entries".to_string(),
        });
    }
    for (node_id, ov) in &config.node_overrides {
        if let Some(lat) = ov.latency_ms {
            if !lat.is_finite() || !(0.0..=60_000.0).contains(&lat) {
                return Err(SimulationError::InvalidConfig {
                    reason: format!(
                        "node_overrides.{node_id}.latency_ms must be finite in [0.0, 60000.0]"
                    ),
                });
            }
        }
        if let Some(fail) = ov.failure_rate_pct {
            if !fail.is_finite() || !(0.0..=100.0).contains(&fail) {
                return Err(SimulationError::InvalidConfig {
                    reason: format!(
                        "node_overrides.{node_id}.failure_rate_pct must be finite in [0.0, 100.0]"
                    ),
                });
            }
        }
        if let Some(cache) = ov.cache_hit_rate_pct {
            if !cache.is_finite() || !(0.0..=100.0).contains(&cache) {
                return Err(SimulationError::InvalidConfig {
                    reason: format!(
                        "node_overrides.{node_id}.cache_hit_rate_pct must be finite in [0.0, 100.0]"
                    ),
                });
            }
        }
        if let Some(rps) = ov.requests_per_second {
            if !rps.is_finite() || rps <= 0.0 || rps > 1_000_000.0 {
                return Err(SimulationError::InvalidConfig {
                    reason: format!(
                        "node_overrides.{node_id}.requests_per_second must be finite in (0.0, 1000000.0]"
                    ),
                });
            }
        }
    }
    Ok(())
}

pub(crate) fn resolve_page<'a>(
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

pub(crate) fn compute_run_id(doc_id: &str, topo_fp: &str, config: &SimulationConfig) -> String {
    let mut h = Sha256::new();
    h.update(doc_id.as_bytes());
    h.update(topo_fp.as_bytes());
    h.update(config.seed.to_le_bytes());
    h.update(config.initial_requests.to_le_bytes());
    if let Some(rps) = config.target_rps {
        h.update(rps.to_bits().to_le_bytes());
    }
    if let Some(burst) = config.burst_multiplier {
        h.update(burst.to_bits().to_le_bytes());
    }
    h.update([u8::from(config.include_control_flow)]);
    if let Some(pid) = &config.page_id {
        h.update(pid.as_bytes());
    }
    h.update(match config.routing_mode {
        crate::RoutingMode::FanOut => &b"fan_out"[..],
        crate::RoutingMode::SinglePath => &b"single_path"[..],
    });
    if !config.node_overrides.is_empty() {
        let serialized = serde_json::to_string(&config.node_overrides).unwrap_or_default();
        h.update(serialized.as_bytes());
    }
    format!(
        "sim_{}",
        hex::encode(h.finalize())
            .chars()
            .take(16)
            .collect::<String>()
    )
}

//! Open/Closed declarative simulation profile registry (`S3-1` + `S3-3`).
//!
//! Seeds service simulation defaults from `p2a-catalog::CatalogRegistry` (`AwsServiceDescriptor`)
//! and supports caller-supplied overrides/custom registrations without hardcoding slug tables.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use p2a_catalog::{CatalogRegistry, SimulationProfileDefaults};
use p2a_schema::model::NodeSimProfile;
use p2a_schema::{Node, NodeKind};

use crate::error::SimulationError;

static BASELINE_CATALOG: OnceLock<Result<CatalogRegistry, String>> = OnceLock::new();

pub(crate) fn baseline_catalog() -> Result<&'static CatalogRegistry, SimulationError> {
    match BASELINE_CATALOG
        .get_or_init(|| CatalogRegistry::from_embedded().map_err(|e| format!("{}: {e}", e.code())))
    {
        Ok(reg) => Ok(reg),
        Err(reason) => Err(SimulationError::Internal {
            message: format!("failed to initialize embedded catalog: {reason}"),
        }),
    }
}

/// Extensible Open/Closed registry of baseline service simulation profiles (`S3-3`).
#[derive(Debug, Clone, Default)]
pub struct SimulationProfileRegistry {
    overrides: BTreeMap<String, SimulationProfileDefaults>,
}

impl SimulationProfileRegistry {
    /// Creates an empty registry falling back to `CatalogRegistry` descriptors and `NodeKind` defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a [`SimulationProfileRegistry`] pre-seeded from all descriptors in `catalog` (`S3-1`).
    pub fn from_catalog(catalog: &CatalogRegistry) -> Self {
        let mut reg = Self::new();
        for desc in catalog.descriptors() {
            if let Some(profile) = &desc.default_simulation_profile {
                reg.index_descriptor_keys(desc, profile.clone());
            }
        }
        reg
    }

    /// Creates a [`SimulationProfileRegistry`] pre-seeded from the embedded baseline catalog.
    pub fn from_embedded_catalog() -> Result<Self, SimulationError> {
        let catalog = baseline_catalog()?;
        Ok(Self::from_catalog(catalog))
    }

    fn index_descriptor_keys(
        &mut self,
        desc: &p2a_catalog::AwsServiceDescriptor,
        profile: SimulationProfileDefaults,
    ) {
        for raw in std::iter::once(desc.id.as_str())
            .chain(std::iter::once(desc.slug.as_str()))
            .chain(desc.entry_id.as_deref())
            .chain(desc.aliases.iter().map(String::as_str))
            .chain(desc.iac_types.iter().map(String::as_str))
        {
            let norm = raw.trim().to_ascii_lowercase();
            if !norm.is_empty() {
                self.overrides.insert(norm, profile.clone());
            }
        }
    }

    /// Registers or overrides the default simulation profile for a service key (slug, alias, entry_id, or IaC type).
    pub fn register_profile(
        &mut self,
        key: impl Into<String>,
        defaults: SimulationProfileDefaults,
    ) {
        let norm = key.into().trim().to_ascii_lowercase();
        if !norm.is_empty() {
            self.overrides.insert(norm, defaults);
        }
    }

    /// Builder-style helper to register a simulation profile override and return `self`.
    pub fn with_profile(
        mut self,
        key: impl Into<String>,
        defaults: SimulationProfileDefaults,
    ) -> Self {
        self.register_profile(key, defaults);
        self
    }

    /// Resolves a baseline [`NodeSimProfile`] for `node` using overrides -> `CatalogRegistry` -> `NodeKind` fallback.
    pub fn profile_for_node(
        &self,
        node: &Node,
        catalog: Option<&CatalogRegistry>,
    ) -> NodeSimProfile {
        if let Some(defaults) = self.lookup_override(node) {
            return node_profile_from_defaults(defaults);
        }
        if let Some(defaults) = catalog.and_then(|c| c.default_simulation_profile_for_node(node)) {
            return node_profile_from_defaults(defaults);
        }
        fallback_profile_for_kind(&node.kind)
    }

    fn lookup_override(&self, node: &Node) -> Option<&SimulationProfileDefaults> {
        if let Some(rt) = node.iac.as_ref().and_then(|i| i.resource_type.as_deref()) {
            if let Some(hit) = self.overrides.get(&rt.trim().to_ascii_lowercase()) {
                return Some(hit);
            }
        }
        if let Some(cref) = &node.catalog_ref {
            if let Some(hit) = self
                .overrides
                .get(&cref.entry_id.trim().to_ascii_lowercase())
            {
                return Some(hit);
            }
            if let Some(hit) = self.overrides.get(&cref.slug.trim().to_ascii_lowercase()) {
                return Some(hit);
            }
        }
        self.overrides.get(&node.label.trim().to_ascii_lowercase())
    }
}

fn node_profile_from_defaults(defaults: &SimulationProfileDefaults) -> NodeSimProfile {
    NodeSimProfile {
        enabled: Some(true),
        latency_ms: defaults.latency_ms,
        failure_rate_pct: None,
        concurrency_limit: defaults.concurrency_limit,
        cache_hit_rate_pct: defaults.cache_hit_rate_pct,
        queue_max_depth: defaults.queue_max_depth,
        cold_start_enabled: defaults.cold_start_enabled,
        requests_per_second: defaults.requests_per_second,
        endpoints: Vec::new(),
    }
}

fn fallback_profile_for_kind(kind: &NodeKind) -> NodeSimProfile {
    let (lat, cold, conc, cache, qmax, rps) = match kind {
        NodeKind::Database => (Some(15.0), Some(false), None, None, None, None),
        NodeKind::Queue => (Some(10.0), Some(false), None, None, Some(1_000), None),
        NodeKind::Actor | NodeKind::TrafficSource => {
            (Some(2.0), Some(false), None, None, None, None)
        }
        NodeKind::ExternalSystem => (Some(45.0), Some(false), None, None, None, None),
        _ => (Some(12.0), Some(false), None, None, None, None),
    };
    NodeSimProfile {
        enabled: Some(true),
        latency_ms: lat,
        failure_rate_pct: None,
        concurrency_limit: conc,
        cache_hit_rate_pct: cache,
        queue_max_depth: qmax,
        cold_start_enabled: cold,
        requests_per_second: rps,
        endpoints: Vec::new(),
    }
}

/// Merges service defaults with per-node and document-level simulation overrides.
/// Priority: `doc_override` > `node_explicit` > `default_prof`.
pub(crate) fn merge_node_profile(
    default_prof: NodeSimProfile,
    node_explicit: Option<&NodeSimProfile>,
    doc_override: Option<&NodeSimProfile>,
) -> NodeSimProfile {
    let mut out = default_prof;
    for layer in [node_explicit, doc_override].into_iter().flatten() {
        if layer.enabled.is_some() {
            out.enabled = layer.enabled;
        }
        if layer.latency_ms.is_some() {
            out.latency_ms = layer.latency_ms;
        }
        if layer.failure_rate_pct.is_some() {
            out.failure_rate_pct = layer.failure_rate_pct;
        }
        if layer.concurrency_limit.is_some() {
            out.concurrency_limit = layer.concurrency_limit;
        }
        if layer.cache_hit_rate_pct.is_some() {
            out.cache_hit_rate_pct = layer.cache_hit_rate_pct;
        }
        if layer.queue_max_depth.is_some() {
            out.queue_max_depth = layer.queue_max_depth;
        }
        if layer.cold_start_enabled.is_some() {
            out.cold_start_enabled = layer.cold_start_enabled;
        }
        if layer.requests_per_second.is_some() {
            out.requests_per_second = layer.requests_per_second;
        }
        if !layer.endpoints.is_empty() {
            out.endpoints = layer.endpoints.clone();
        }
    }
    out
}

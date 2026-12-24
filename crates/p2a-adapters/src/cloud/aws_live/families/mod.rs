//! Built-in AWS discoverer family registry and built-in discoverer wiring (`S3-4`).

mod ecs;
mod elb_health;
mod extended;
mod network;
mod services;

use std::sync::OnceLock;

use super::actions::AwsDiscovererRegistry;

/// Returns the shared process-wide registry seeded with all built-in AWS discoverers.
pub(super) fn default_discoverer_registry() -> &'static AwsDiscovererRegistry {
    static REGISTRY: OnceLock<AwsDiscovererRegistry> = OnceLock::new();
    REGISTRY.get_or_init(build_builtin_discoverer_registry)
}

/// Constructs a fresh registry populated with all built-in network, service, and extended discoverers.
pub(super) fn build_builtin_discoverer_registry() -> AwsDiscovererRegistry {
    let mut reg = AwsDiscovererRegistry::new();
    network::register_network_discoverers(&mut reg);
    services::register_service_discoverers(&mut reg);
    extended::register_extended_discoverers(&mut reg);
    reg
}

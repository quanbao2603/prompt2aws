//! Aggregate application service containers (`AppServices` & pure core `PureAppServices`) (`P0-6`, `P1-3`).
//!
//! `AppServices` is constructed ONCE at the composition root (`p2a-infrastructure::AppContainer`)
//! and injected into inbound entrypoints (Server, CLI, MCP, Desktop) so handlers never import
//! concrete outbound adapters or persistence types directly.
//! `PureAppServices` provides the zero-persistence, zero-network subset for offline execution and pure tests.

mod facades;
mod wiring;

pub use wiring::{
    canonicalize_discovery_target, validate_loopback_http_endpoint, AppServices, PureAppServices,
};

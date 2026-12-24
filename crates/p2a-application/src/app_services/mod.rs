//! Aggregate application service containers (`AppServices` & pure core `PureAppServices`) (`S2-2`, `P0-6`, `P1-3`).
//!
//! `AppServices` is constructed ONCE at the composition root (`p2a-infrastructure::AppContainer`)
//! and injected into inbound entrypoints (Server, CLI, MCP) via cohesive narrow domain facades.

mod facade_accessors;
mod ports_bundle;
mod wiring;

pub use crate::ai_service::model_profile::AuthDeleteOutcome;
pub use crate::ai_service::NewChatTurn;
pub use ports_bundle::{AppServicePortOverrides, AppServicePorts, PureAppServices};
pub use wiring::{canonicalize_discovery_target, AppServices};

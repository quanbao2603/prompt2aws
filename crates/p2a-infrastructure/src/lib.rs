//! Infrastructure composition, configuration, and secret-safe stderr logging (`AGENTS.md` §4 & §16.0).

pub mod config;
pub mod icon_sync;
pub mod logging;
pub mod wiring;

pub use config::{P2aConfig, DEFAULT_BIND_HOST, DEFAULT_MAX_BODY_BYTES, DEFAULT_SERVER_PORT};
pub use icon_sync::{
    default_icon_cache_dir, load_catalog_from_dir, sync_official_aws_icons, IconSyncSummary,
};
pub use logging::log_redacted_stderr;
pub use wiring::{
    build_ai_provider_by_name, build_ai_provider_with_options, build_cloud_discovery_by_target,
    build_cloud_discovery_by_target_with_profile, build_default_secret_store,
    build_iac_cli_validator, InfraError, RuntimeWiring,
};

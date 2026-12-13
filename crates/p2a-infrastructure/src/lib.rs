//! Infrastructure composition, configuration, and secret-safe stderr logging (`AGENTS.md` §4 & §16.0).

pub mod ai_adapters;
pub mod catalog_adapters;
pub mod cloud_adapters;
pub mod config;
pub mod container;
pub mod container_read_existing;
pub mod icon_sync;
pub mod logging;
pub mod persistent_model_store;
pub mod port_adapters;
mod read_existing_repo;
mod wiring;

pub use config::{P2aConfig, DEFAULT_BIND_HOST, DEFAULT_MAX_BODY_BYTES, DEFAULT_SERVER_PORT};
pub use container::{AppContainer, AppContainerConfig};
pub use container_read_existing::{ReadExistingContainer, ReadExistingDbState};
pub use icon_sync::{
    default_icon_cache_dir, load_catalog_from_dir, load_catalog_with_assets_from_dir,
    sync_official_aws_icons, sync_official_aws_icons_cancellable, write_staged_catalog,
    IconSyncSummary, GENERATED_CATALOG_FILENAME,
};
pub use logging::log_redacted_stderr;
pub use p2a_persistence::{
    FileWorkspaceLeaseManager, InMemoryWorkspaceLeaseManager, WorkspaceProjectStore,
    WorkspaceWriteLock, WriteLockLease, CURRENT_DB_MIGRATION_VERSION,
};
pub use port_adapters::{
    DefaultAiProviderFactory, DefaultAiProviderProbe, DefaultCloudDiscoveryFactory,
    FsIconAssetResolver, InMemoryModelProfileStore, OfficialCatalogSyncAdapter,
    PersistentModelProfileStore,
};
pub use wiring::InfraError;

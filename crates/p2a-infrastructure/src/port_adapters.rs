//! Re-exports of all 6 hexagonal port adapters wired inside `p2a-infrastructure`.

pub use crate::ai_adapters::{
    DefaultAiProviderFactory, DefaultAiProviderProbe, InMemoryModelProfileStore,
};
pub use crate::catalog_adapters::{FsIconAssetResolver, OfficialCatalogSyncAdapter};
pub use crate::cloud_adapters::DefaultCloudDiscoveryFactory;
pub use crate::persistent_model_store::PersistentModelProfileStore;

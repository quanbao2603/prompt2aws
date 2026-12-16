//! Catalog & official AWS Architecture Icons sync adapters (`AGENTS.md` §14, `P0-6`, `P1-7`).

pub mod adapters;
pub mod icon_sync;
pub mod net;

pub use adapters::{
    load_cached_catalog_read_only, resolve_catalog_dir, CatalogArchiveSyncAdapter,
    FsIconAssetResolver, OfficialCatalogSyncAdapter,
};
pub use icon_sync::{
    default_icon_cache_dir, load_catalog_from_dir, load_catalog_with_assets_from_dir,
    sync_official_aws_icons, sync_official_aws_icons_cancellable,
    sync_official_aws_icons_with_policy, write_staged_catalog, IconSyncSummary, SvgAssetMap,
    GENERATED_CATALOG_FILENAME,
};

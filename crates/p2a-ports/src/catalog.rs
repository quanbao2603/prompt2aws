//! Pure catalog sync and SVG icon asset resolver ports (`AGENTS.md` §4 & §14, `P1-3`).
//!
//! Zero filesystem/HTTP/catalog-crate dependencies — depends strictly on `p2a-schema` DTOs
//! so `p2a-ports` stays pure core with zero OS, network, or runtime dependencies.

use std::collections::BTreeMap;

use p2a_schema::catalog::GeneratedCatalog;
use serde::{Deserialize, Serialize};

use crate::cancellation::CancellationCheck;
use crate::error::PortError;

/// Verified outcome of syncing or loading the official AWS Architecture Icons catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSyncResult {
    pub catalog: GeneratedCatalog,
    /// Relative asset path -> verified SVG bytes (empty when running metadata-only).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assets: BTreeMap<String, Vec<u8>>,
    /// Display path or origin of the cache (e.g. `~/.prompt2aws/icons` or `"embedded"`).
    pub cache_location: String,
    /// Asset availability mode (`"with-assets"` or `"metadata-only"`).
    pub asset_mode: String,
    /// SHA-256 hex digest of the source icon archive.
    pub archive_sha256: String,
    /// Deterministic `content_hash` verified against `catalog.content_hash`.
    pub content_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    pub total_icons: usize,
    pub svg_assets_count: usize,
    /// `true` when existing local cache already matched `content_hash` and required no rewrite.
    pub unchanged: bool,
}

/// Read-only local cache loader for verified AWS icon catalog data (`P1-3`, `ADR-023`).
pub trait CatalogCacheReader: Send + Sync {
    /// Loads the currently cached `GeneratedCatalog` + verified SVG assets (verifying
    /// `content_hash` integrity). Returns `Ok(None)` when no local cache is present.
    fn load_cached_catalog(&self) -> Result<Option<CatalogSyncResult>, PortError>;
}

/// Remote outbound port for downloading and verifying official AWS icons (`P1-3`, `ADR-023`).
pub trait CatalogRemoteSyncer: Send + Sync {
    /// Downloads the latest official AWS icon archive (SSRF-guarded), verifies checksums
    /// and `content_hash`, atomically stages into local cache, and returns the verified result.
    fn sync_official_aws_icons(
        &self,
        cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncResult, PortError>;
}

/// Outbound port for importing a local official AWS Architecture Icons ZIP archive (`S2-7`).
pub trait CatalogArchiveSyncPort: Send + Sync {
    /// Parses, verifies, and stages verified SVG icons and `generated_catalog` from local ZIP bytes.
    fn sync_from_archive_bytes(&self, archive_bytes: &[u8])
        -> Result<CatalogSyncResult, PortError>;
}

/// Single-purpose outbound port for resolving path-safe AWS SVG icon bytes (`P1-3`).
pub trait IconAssetResolverPort: Send + Sync {
    fn resolve_svg_bytes(&self, asset_path: &str) -> Result<Option<Vec<u8>>, PortError>;
    fn asset_mode_str(&self) -> &'static str;
}

//! Shared live catalog & SVG icon resolution use-case service (`AGENTS.md` §4 & §14, `P0-6`/`P1-3`).
//!
//! Owns a single shared `Arc<RwLock<Arc<CatalogRegistry>>>` across the entire application so
//! `sync_official_icons` atomically swaps the live registry for EVERY service and route —
//! eliminating the stale catalog bug (`P1-5`). Zero OS/HTTP/Tokio dependencies (`wasm32` clean).

use std::sync::{Arc, RwLock};

use p2a_catalog::{CatalogAssetMode, CatalogRegistry};
use p2a_export::IconAssetProvider;
use p2a_ports::{
    CancellationCheck, CatalogSyncPort, CatalogSyncResult, IconAssetResolverPort, PortError,
};
use p2a_schema::catalog::CatalogIconEntry;
use serde::{Deserialize, Serialize};

use crate::catalog_metadata::build_catalog_metadata;
pub use crate::catalog_metadata::{BuiltinContainerMeta, CatalogMetadataResponse};
use crate::ApplicationError;

/// Lightweight summary of a verified catalog sync operation (safe for JSON API / CLI responses).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSyncSummary {
    pub cache_location: String,
    pub asset_mode: String,
    pub archive_sha256: String,
    pub content_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    pub total_icons: usize,
    pub svg_assets_count: usize,
    pub unchanged: bool,
}

impl CatalogSyncSummary {
    pub fn from_result(result: &CatalogSyncResult) -> Self {
        Self {
            cache_location: result.cache_location.clone(),
            asset_mode: result.asset_mode.clone(),
            archive_sha256: result.archive_sha256.clone(),
            content_hash: result.content_hash.clone(),
            release_date: result.release_date.clone(),
            total_icons: result.total_icons,
            svg_assets_count: result.svg_assets_count,
            unchanged: result.unchanged,
        }
    }
}

/// Pure metadata-only fallback resolver used when running without local SVG files (e.g., WASM).
#[derive(Debug, Default, Clone, Copy)]
pub struct MetadataOnlyIconResolver;

impl IconAssetResolverPort for MetadataOnlyIconResolver {
    fn resolve_svg_bytes(&self, _asset_path: &str) -> Result<Option<Vec<u8>>, PortError> {
        Ok(None)
    }

    fn asset_mode_str(&self) -> &'static str {
        "metadata-only"
    }
}

/// Adapter bridging `IconAssetResolverPort` to `p2a_export::IconAssetProvider` so every
/// entrypoint (Server, CLI, MCP, Desktop) exports with verified local SVG icons.
#[derive(Clone)]
pub struct CatalogIconAssetProvider {
    resolver: Arc<dyn IconAssetResolverPort>,
}

impl std::fmt::Debug for CatalogIconAssetProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogIconAssetProvider")
            .field("asset_mode", &self.resolver.asset_mode_str())
            .finish()
    }
}

impl CatalogIconAssetProvider {
    pub fn new(resolver: Arc<dyn IconAssetResolverPort>) -> Self {
        Self { resolver }
    }
}

impl IconAssetProvider for CatalogIconAssetProvider {
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>> {
        self.resolver.resolve_svg_bytes(relative_asset_path).ok()?
    }
}

/// Application service managing the single live `CatalogRegistry` snapshot, catalog search,
/// path-safe SVG icon lookup, and atomic official AWS icon synchronization.
pub struct CatalogService {
    registry: Arc<RwLock<Arc<CatalogRegistry>>>,
    sync_port: Option<Arc<dyn CatalogSyncPort>>,
    icon_resolver: Arc<dyn IconAssetResolverPort>,
}

impl std::fmt::Debug for CatalogService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let snap = self.snapshot();
        f.debug_struct("CatalogService")
            .field("asset_mode", &snap.asset_mode())
            .field("total_icons", &snap.catalog().icons.len())
            .field("has_sync_port", &self.sync_port.is_some())
            .finish()
    }
}

impl CatalogService {
    pub fn new(
        initial: Arc<CatalogRegistry>,
        sync_port: Option<Arc<dyn CatalogSyncPort>>,
        icon_resolver: Arc<dyn IconAssetResolverPort>,
    ) -> Self {
        Self {
            registry: Arc::new(RwLock::new(initial)),
            sync_port,
            icon_resolver,
        }
    }

    /// Pure WASM-safe constructor backed by the embedded AWS metadata snapshot.
    pub fn from_embedded() -> Result<Self, ApplicationError> {
        let embedded = CatalogRegistry::from_embedded()?;
        Ok(Self::new(
            Arc::new(embedded),
            None,
            Arc::new(MetadataOnlyIconResolver),
        ))
    }

    /// Convenience constructor wrapping an existing `CatalogRegistry` without sync or FS icons.
    pub fn with_registry(initial: Arc<CatalogRegistry>) -> Self {
        Self::new(initial, None, Arc::new(MetadataOnlyIconResolver))
    }

    /// Returns an atomic snapshot of the active `CatalogRegistry`.
    pub fn snapshot(&self) -> Arc<CatalogRegistry> {
        let guard = self
            .registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(&guard)
    }

    /// Atomically replaces the live `CatalogRegistry` snapshot for all consumers.
    pub fn swap_registry(&self, next: Arc<CatalogRegistry>) {
        let mut guard = self
            .registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = next;
    }

    /// Searches catalog icons by query string (returns cloned entries from the live snapshot).
    pub fn search(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry> {
        let snap = self.snapshot();
        snap.search(query, limit).into_iter().cloned().collect()
    }

    /// Looks up a single catalog icon entry by its canonical `entry_id`.
    pub fn get(&self, entry_id: &str) -> Option<CatalogIconEntry> {
        let snap = self.snapshot();
        snap.get(entry_id).cloned()
    }

    /// Lists deterministic top catalog entries for empty-query browsing.
    pub fn browse(&self, limit: usize) -> Vec<CatalogIconEntry> {
        let snap = self.snapshot();
        snap.browse(limit).into_iter().cloned().collect()
    }

    /// Convenience helper returning `browse(limit)` for blank queries or `search(query, limit)`.
    pub fn search_or_browse(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            self.browse(limit)
        } else {
            self.search(trimmed, limit)
        }
    }

    /// Reports the active catalog asset mode (`WithAssets` vs `MetadataOnly`).
    pub fn asset_mode(&self) -> CatalogAssetMode {
        self.snapshot().asset_mode()
    }

    /// Reports the active catalog asset mode as a canonical string (`"with-assets"` | `"metadata-only"`).
    pub fn asset_mode_str(&self) -> &'static str {
        self.snapshot().asset_mode().as_str()
    }

    /// Resolves path-safe verified SVG bytes via the wired `IconAssetResolverPort`.
    pub fn resolve_icon_svg(&self, asset_path: &str) -> Result<Option<Vec<u8>>, ApplicationError> {
        self.icon_resolver
            .resolve_svg_bytes(asset_path)
            .map_err(ApplicationError::Port)
    }

    /// Returns an `IconAssetProvider` view for `ExportArchitectureService` backed by this service.
    pub fn icon_asset_provider(&self) -> CatalogIconAssetProvider {
        CatalogIconAssetProvider::new(Arc::clone(&self.icon_resolver))
    }

    /// Synchronizes official AWS Architecture Icons via `CatalogSyncPort` and atomically swaps
    /// the live `RwLock<Arc<CatalogRegistry>>` so ALL services immediately observe synced icons.
    pub fn sync_official_icons(
        &self,
        cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncSummary, ApplicationError> {
        if cancel.is_cancelled() {
            return Err(ApplicationError::Port(PortError::cancelled()));
        }
        let Some(ref sync_port) = self.sync_port else {
            return Err(ApplicationError::Port(PortError::not_supported(
                "catalog synchronization is not configured in this runtime",
            )));
        };

        let result = sync_port.sync_official_aws_icons(cancel)?;
        let current_rules = self.snapshot().rules().clone();
        let mode = if result.asset_mode == CatalogAssetMode::WithAssets.as_str() {
            CatalogAssetMode::WithAssets
        } else {
            CatalogAssetMode::MetadataOnly
        };
        let next_registry =
            CatalogRegistry::from_parts(result.catalog.clone(), current_rules, mode)?;
        let summary = CatalogSyncSummary::from_result(&result);
        self.swap_registry(Arc::new(next_registry));
        Ok(summary)
    }

    /// Attempts to reload a locally cached catalog via `CatalogSyncPort::load_cached_catalog`.
    pub fn reload_from_cache(&self) -> Result<Option<CatalogSyncSummary>, ApplicationError> {
        let Some(ref sync_port) = self.sync_port else {
            return Ok(None);
        };
        let Some(result) = sync_port.load_cached_catalog()? else {
            return Ok(None);
        };
        let current_rules = self.snapshot().rules().clone();
        let mode = if result.asset_mode == CatalogAssetMode::WithAssets.as_str() {
            CatalogAssetMode::WithAssets
        } else {
            CatalogAssetMode::MetadataOnly
        };
        let next_registry =
            CatalogRegistry::from_parts(result.catalog.clone(), current_rules, mode)?;
        let summary = CatalogSyncSummary::from_result(&result);
        self.swap_registry(Arc::new(next_registry));
        Ok(Some(summary))
    }

    /// Returns authoritative AWS container hierarchy rules, curated service metadata (with
    /// `description`, `short_label`, and `semantic_tags`), quick-connect slugs, and canonical
    /// built-in AWS container presets (`P0-8`, `P3-1`).
    pub fn metadata(&self) -> CatalogMetadataResponse {
        let snap = self.snapshot();
        build_catalog_metadata(&snap)
    }
}

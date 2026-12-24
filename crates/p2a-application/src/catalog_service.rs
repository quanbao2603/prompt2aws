//! Shared live catalog & SVG icon resolution use-case service (`AGENTS.md` §4 & §14, `P0-6`/`P1-3`).
//!
//! Owns a single shared `Arc<RwLock<Arc<CatalogRegistry>>>` across the entire application so
//! `sync_official_icons` atomically swaps the live registry for EVERY service and route —
//! eliminating the stale catalog bug (`P1-5`). Zero OS, HTTP, or Tokio runtime dependencies (pure core).

use std::sync::{Arc, RwLock};

use p2a_catalog::{CatalogAssetMode, CatalogRegistry};
use p2a_export::IconAssetProvider;
use p2a_ports::{
    CancellationCheck, CatalogCacheReader, CatalogRemoteSyncer, CatalogSyncResult,
    IconAssetResolverPort, PortError,
};
use p2a_schema::catalog::CatalogIconEntry;
use serde::{Deserialize, Serialize};

use crate::catalog_metadata::build_catalog_metadata;
pub use crate::catalog_metadata::{BuiltinContainerMeta, CatalogMetadataResponse};
use crate::ApplicationError;

/// Lightweight summary of catalog counts, asset mode, and content hash (`S2-2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSummaryInfo {
    pub asset_mode: String,
    pub offline_rendering_ready: bool,
    pub schema_version: u32,
    pub release_date: Option<String>,
    pub content_hash: String,
    pub counts: p2a_schema::catalog::CatalogCounts,
    pub curated_services: usize,
    pub coverage_status: String,
    pub uncovered_services: Vec<String>,
}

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

/// Pure metadata-only fallback resolver used when running without local SVG files.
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
    cache_reader: Option<Arc<dyn CatalogCacheReader>>,
    remote_syncer: Option<Arc<dyn CatalogRemoteSyncer>>,
    icon_resolver: Arc<dyn IconAssetResolverPort>,
}

impl std::fmt::Debug for CatalogService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let snap = self.snapshot();
        f.debug_struct("CatalogService")
            .field("asset_mode", &snap.asset_mode())
            .field("total_icons", &snap.total_icons())
            .field("has_cache_reader", &self.cache_reader.is_some())
            .field("has_remote_syncer", &self.remote_syncer.is_some())
            .finish()
    }
}

impl CatalogService {
    pub fn new(
        initial: Arc<CatalogRegistry>,
        cache_reader: Option<Arc<dyn CatalogCacheReader>>,
        remote_syncer: Option<Arc<dyn CatalogRemoteSyncer>>,
        icon_resolver: Arc<dyn IconAssetResolverPort>,
    ) -> Self {
        Self {
            registry: Arc::new(RwLock::new(initial)),
            cache_reader,
            remote_syncer,
            icon_resolver,
        }
    }

    /// Pure core constructor backed by the embedded AWS metadata snapshot.
    pub fn from_embedded() -> Result<Self, ApplicationError> {
        let embedded = CatalogRegistry::from_embedded()?;
        Ok(Self::new(
            Arc::new(embedded),
            None,
            None,
            Arc::new(MetadataOnlyIconResolver),
        ))
    }

    /// Convenience constructor wrapping an existing `CatalogRegistry` without sync or FS icons.
    pub fn with_registry(initial: Arc<CatalogRegistry>) -> Self {
        Self::new(initial, None, None, Arc::new(MetadataOnlyIconResolver))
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

    /// Synchronizes official AWS Architecture Icons via `CatalogRemoteSyncer` and atomically swaps
    /// the live `RwLock<Arc<CatalogRegistry>>` so ALL services immediately observe synced icons.
    pub fn sync_official_icons(
        &self,
        cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncSummary, ApplicationError> {
        if cancel.is_cancelled() {
            return Err(ApplicationError::Port(PortError::cancelled()));
        }
        let Some(ref remote_syncer) = self.remote_syncer else {
            return Err(ApplicationError::Port(PortError::not_supported(
                "catalog synchronization is not configured in this runtime",
            )));
        };

        let result = remote_syncer.sync_official_aws_icons(cancel)?;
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

    /// Attempts to reload a locally cached catalog via `CatalogCacheReader::load_cached_catalog`.
    pub fn reload_from_cache(&self) -> Result<Option<CatalogSyncSummary>, ApplicationError> {
        let Some(ref cache_reader) = self.cache_reader else {
            return Ok(None);
        };
        let Some(result) = cache_reader.load_cached_catalog()? else {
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

    /// Returns lightweight catalog asset mode, SHA-256 content hash, counts, and curated rule count.
    pub fn summary(&self) -> CatalogSummaryInfo {
        let snap = self.snapshot();
        let uncovered_services = snap.uncovered_service_ids();
        CatalogSummaryInfo {
            asset_mode: snap.asset_mode().as_str().to_string(),
            offline_rendering_ready: snap.asset_mode().supports_offline_rendering(),
            schema_version: snap.schema_version(),
            release_date: snap.release_date().map(str::to_string),
            content_hash: snap.content_hash().to_string(),
            counts: snap.counts_snapshot(),
            curated_services: snap.curated_services_count(),
            coverage_status: format!("{:?}", snap.coverage_status()),
            uncovered_services,
        }
    }
}

// --- CatalogAdminService (formerly catalog_admin.rs) ---

use p2a_ports::{
    CancellationCheck as AdminCancel, CatalogArchiveSyncPort, PortError as AdminPortError,
};

/// Single-responsibility service for catalog icon sync, archive ingestion, and rule-coverage reporting.
#[derive(Clone)]
pub struct CatalogAdminService {
    catalog: Arc<CatalogService>,
    archive_sync: Option<Arc<dyn CatalogArchiveSyncPort>>,
}

impl std::fmt::Debug for CatalogAdminService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogAdminService")
            .field("has_archive_sync", &self.archive_sync.is_some())
            .finish()
    }
}

impl CatalogAdminService {
    pub fn new(
        catalog: Arc<CatalogService>,
        archive_sync: Option<Arc<dyn CatalogArchiveSyncPort>>,
    ) -> Self {
        Self {
            catalog,
            archive_sync,
        }
    }

    pub fn has_archive_sync(&self) -> bool {
        self.archive_sync.is_some()
    }

    /// Synchronizes official AWS icons via remote HTTP syncer and swaps live catalog atomically.
    pub fn sync_official_icons(
        &self,
        cancel: &dyn AdminCancel,
    ) -> Result<CatalogSyncSummary, ApplicationError> {
        self.catalog.sync_official_icons(cancel)
    }

    /// Reloads a locally cached catalog if available.
    pub fn reload_from_cache(&self) -> Result<Option<CatalogSyncSummary>, ApplicationError> {
        self.catalog.reload_from_cache()
    }

    /// Parses & caches an offline AWS icon ZIP archive via `CatalogArchiveSyncPort` and atomically
    /// swaps the live `CatalogRegistry`.
    pub fn sync_from_archive_bytes(
        &self,
        archive_bytes: &[u8],
    ) -> Result<CatalogSyncSummary, ApplicationError> {
        let Some(ref port) = self.archive_sync else {
            return Err(ApplicationError::Port(AdminPortError::capability_disabled(
                "offline AWS icon archive parser is disabled or unconfigured in this build",
            )));
        };
        let result = port.sync_from_archive_bytes(archive_bytes)?;
        let current_rules = self.catalog.snapshot().rules().clone();
        let mode = if result.asset_mode == CatalogAssetMode::WithAssets.as_str() {
            CatalogAssetMode::WithAssets
        } else {
            CatalogAssetMode::MetadataOnly
        };
        let next_registry =
            CatalogRegistry::from_parts(result.catalog.clone(), current_rules, mode)?;
        let summary = CatalogSyncSummary::from_result(&result);
        self.catalog.swap_registry(Arc::new(next_registry));
        Ok(summary)
    }

    /// Lists service slugs in the live catalog that currently lack explicit curated rules (relying on fallback).
    pub fn list_uncovered_services(&self) -> Vec<String> {
        let snap = self.catalog.snapshot();
        snap.uncovered_service_ids()
    }
}

// --- ValidationService (formerly validation_service.rs) ---

use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

/// Application service orchestrating 4-layer architecture validation against the live catalog.
#[derive(Debug, Clone)]
pub struct ValidationService {
    catalog: Arc<CatalogService>,
}

impl ValidationService {
    pub fn new(catalog: Arc<CatalogService>) -> Self {
        Self { catalog }
    }

    /// Runs full 4-layer `ArchitectureValidator` against the live `CatalogService` snapshot.
    pub fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        let snap = self.catalog.snapshot();
        ArchitectureValidator::new(&snap).validate(doc, options)
    }

    /// Convenience helper validating with `ValidatorOptions::default()`.
    pub fn validate_document_default(&self, doc: &ArchitectureDocument) -> ValidationReport {
        self.validate_document(doc, ValidatorOptions::default())
    }

    /// Validates `doc` and returns `Err(ApplicationError::ValidationBlocked)` on any blocking error.
    pub fn validate_or_block(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> Result<ValidationReport, ApplicationError> {
        let report = self.validate_document(doc, options);
        if report.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report });
        }
        Ok(report)
    }
}

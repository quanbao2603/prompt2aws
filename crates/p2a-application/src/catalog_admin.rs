//! Catalog administration & local archive icon synchronization service (`S2-7`).
//!
//! Keeps `p2a-application` strictly free of `zip` (Gate 1) by delegating raw ZIP parsing and cache
//! persistence through `CatalogArchiveSyncPort` injected from the outer infrastructure layer.

use std::sync::Arc;

use p2a_catalog::{compute_uncovered_services, CatalogAssetMode, CatalogRegistry};
use p2a_ports::{CancellationCheck, CatalogArchiveSyncPort, PortError};

use crate::catalog_service::{CatalogService, CatalogSyncSummary};
use crate::ApplicationError;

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
        cancel: &dyn CancellationCheck,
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
            return Err(ApplicationError::Port(PortError::capability_disabled(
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
        compute_uncovered_services(snap.catalog(), snap.rules())
    }
}

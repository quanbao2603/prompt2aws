//! Catalog & SVG icon asset outbound port adapters (`FsIconAssetResolver`, `OfficialCatalogSyncAdapter`).

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use p2a_catalog::validate_archive_entry_path;
use p2a_ports::{
    port_error_codes, CancellationCheck, CatalogSyncPort, CatalogSyncResult, IconAssetResolverPort,
    PortError, PortErrorCategory,
};
use p2a_security::OutboundNetPolicy;

use crate::icon_sync::{
    default_icon_cache_dir, load_catalog_with_assets_from_dir, sync_official_aws_icons_with_policy,
    GENERATED_CATALOG_FILENAME,
};
use crate::wiring::InfraError;

const MAX_SINGLE_ICON_BYTES: u64 = 2 * 1024 * 1024;

/// Path-safe filesystem SVG icon resolver shared across Server, CLI, MCP, and Desktop.
#[derive(Debug, Clone)]
pub struct FsIconAssetResolver {
    catalog_root: Arc<RwLock<Option<PathBuf>>>,
}

impl FsIconAssetResolver {
    pub fn new(initial_root: Option<PathBuf>) -> Self {
        Self {
            catalog_root: Arc::new(RwLock::new(initial_root)),
        }
    }

    pub fn from_shared_root(catalog_root: Arc<RwLock<Option<PathBuf>>>) -> Self {
        Self { catalog_root }
    }

    pub fn shared_root(&self) -> Arc<RwLock<Option<PathBuf>>> {
        Arc::clone(&self.catalog_root)
    }

    pub fn set_root(&self, next: Option<PathBuf>) {
        let mut guard = self
            .catalog_root
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = next;
    }

    pub fn current_root(&self) -> Option<PathBuf> {
        let guard = self
            .catalog_root
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.clone()
    }
}

impl IconAssetResolverPort for FsIconAssetResolver {
    fn resolve_svg_bytes(&self, asset_path: &str) -> Result<Option<Vec<u8>>, PortError> {
        let safe_rel = validate_archive_entry_path(asset_path).map_err(|err| {
            PortError::policy_denied(format!("invalid icon asset path '{asset_path}': {err}"))
        })?;
        let Some(root) = self.current_root() else {
            return Ok(None);
        };
        let Ok(canonical_root) = fs::canonicalize(&root) else {
            return Ok(None);
        };
        let mut candidate = canonical_root.clone();
        for seg in safe_rel.split('/') {
            if !seg.is_empty() {
                candidate.push(seg);
            }
        }
        let Ok(canonical_file) = fs::canonicalize(&candidate) else {
            return Ok(None);
        };
        if !canonical_file.starts_with(&canonical_root) {
            return Err(PortError::policy_denied(format!(
                "icon path '{asset_path}' escapes catalog root"
            )));
        }
        let meta = fs::metadata(&canonical_file).map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed reading icon metadata: {e}"),
                false,
            )
        })?;
        if meta.len() > MAX_SINGLE_ICON_BYTES {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!(
                    "SVG icon '{}' exceeds size limit ({} > {MAX_SINGLE_ICON_BYTES} bytes)",
                    asset_path,
                    meta.len()
                ),
                false,
            ));
        }
        let bytes = fs::read(&canonical_file).map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed reading SVG icon: {e}"),
                false,
            )
        })?;
        Ok(Some(bytes))
    }

    fn asset_mode_str(&self) -> &'static str {
        match self.current_root() {
            Some(root) if root.join("icons").is_dir() => "with-assets",
            _ => "metadata-only",
        }
    }
}

/// Outbound `CatalogSyncPort` implementation wrapping SSRF-guarded official AWS icon sync
/// and SHA-256 `content_hash` cache verification (`AGENTS.md` §14).
#[derive(Debug, Clone)]
pub struct OfficialCatalogSyncAdapter {
    explicit_dir: Option<PathBuf>,
    shared_icon_root: Arc<RwLock<Option<PathBuf>>>,
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl OfficialCatalogSyncAdapter {
    pub fn new(
        explicit_dir: Option<PathBuf>,
        shared_icon_root: Arc<RwLock<Option<PathBuf>>>,
    ) -> Self {
        Self {
            explicit_dir,
            shared_icon_root,
            policy_override: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_policy_override(
        mut self,
        policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    ) -> Self {
        self.policy_override = policy_override;
        self
    }

    fn active_policy_override(&self) -> Option<OutboundNetPolicy> {
        self.policy_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn resolve_target_dir(&self) -> Result<PathBuf, PortError> {
        if let Some(ref explicit) = self.explicit_dir {
            return Ok(explicit.clone());
        }
        let current = self
            .shared_icon_root
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        if let Some(root) = current {
            return Ok(root);
        }
        default_icon_cache_dir().ok_or_else(|| {
            PortError::not_configured("could not resolve local AWS icon cache directory")
        })
    }
}

impl CatalogSyncPort for OfficialCatalogSyncAdapter {
    fn sync_official_aws_icons(
        &self,
        cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncResult, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let target_dir = self.resolve_target_dir()?;
        let policy_override = self.active_policy_override();
        let (registry, assets, summary) =
            sync_official_aws_icons_with_policy(&target_dir, policy_override.as_ref(), cancel)
                .map_err(|err| match err {
                    InfraError::Port(pe) => pe,
                    other => PortError::new(
                        port_error_codes::NETWORK_ERROR,
                        PortErrorCategory::Network,
                        other.to_string(),
                        true,
                    ),
                })?;

        {
            let mut guard = self
                .shared_icon_root
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = Some(target_dir);
        }

        let catalog = registry.catalog().clone();
        Ok(CatalogSyncResult {
            total_icons: catalog.icons.len(),
            svg_assets_count: assets.len(),
            archive_sha256: catalog.source.archive_sha256.clone(),
            content_hash: catalog.content_hash.clone(),
            release_date: catalog.source.release_date.clone(),
            cache_location: summary.cache_dir,
            asset_mode: summary.asset_mode,
            unchanged: summary.unchanged,
            catalog,
            assets,
        })
    }

    fn load_cached_catalog(&self) -> Result<Option<CatalogSyncResult>, PortError> {
        let Ok(target_dir) = self.resolve_target_dir() else {
            return Ok(None);
        };
        if !target_dir.join(GENERATED_CATALOG_FILENAME).is_file() {
            return Ok(None);
        }
        let (registry, assets) =
            load_catalog_with_assets_from_dir(&target_dir).map_err(|err| match err {
                InfraError::Port(pe) => pe,
                other => PortError::new(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    other.to_string(),
                    false,
                ),
            })?;
        let catalog = registry.catalog().clone();
        Ok(Some(CatalogSyncResult {
            total_icons: catalog.icons.len(),
            svg_assets_count: assets.len(),
            archive_sha256: catalog.source.archive_sha256.clone(),
            content_hash: catalog.content_hash.clone(),
            release_date: catalog.source.release_date.clone(),
            cache_location: target_dir.display().to_string(),
            asset_mode: registry.asset_mode().as_str().to_string(),
            unchanged: true,
            catalog,
            assets,
        }))
    }
}

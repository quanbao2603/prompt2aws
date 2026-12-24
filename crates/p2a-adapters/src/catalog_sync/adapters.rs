//! Catalog & SVG icon asset outbound port adapters (`FsIconAssetResolver`, `OfficialCatalogSyncAdapter`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use p2a_catalog::{
    parse_aws_icon_zip, validate_archive_entry_path, ArchiveParseOptions, ArchiveProvenance,
    CatalogAssetMode, OFFICIAL_AWS_ICONS_PAGE_URL,
};
use p2a_ports::{
    port_error_codes, CancellationCheck, CatalogArchiveSyncPort, CatalogCacheReader,
    CatalogRemoteSyncer, CatalogSyncResult, IconAssetResolverPort, PortError, PortErrorCategory,
};
use p2a_security::OutboundNetPolicy;

use super::icon_sync::{
    default_icon_cache_dir, load_catalog_with_assets_from_dir, sync_official_aws_icons_with_policy,
    write_staged_catalog, SvgAssetMap, GENERATED_CATALOG_FILENAME,
};

const MAX_SINGLE_ICON_BYTES: u64 = 2 * 1024 * 1024;

/// Path-safe SVG icon resolver backed by an in-memory SHA-256 verified `SvgAssetMap` cache
/// (with path-safe filesystem fallback when uncached) shared across Server, CLI, and MCP (`CORE-P0-5`).
#[derive(Debug, Clone)]
pub struct FsIconAssetResolver {
    catalog_root: Arc<RwLock<Option<PathBuf>>>,
    verified_assets: Arc<RwLock<Option<SvgAssetMap>>>,
}

impl FsIconAssetResolver {
    pub fn new(initial_root: Option<PathBuf>) -> Self {
        Self {
            catalog_root: Arc::new(RwLock::new(initial_root)),
            verified_assets: Arc::new(RwLock::new(None)),
        }
    }

    pub fn from_shared_root(catalog_root: Arc<RwLock<Option<PathBuf>>>) -> Self {
        Self {
            catalog_root,
            verified_assets: Arc::new(RwLock::new(None)),
        }
    }

    pub fn from_shared_state(
        catalog_root: Arc<RwLock<Option<PathBuf>>>,
        verified_assets: Arc<RwLock<Option<SvgAssetMap>>>,
    ) -> Self {
        Self {
            catalog_root,
            verified_assets,
        }
    }

    pub fn shared_root(&self) -> Arc<RwLock<Option<PathBuf>>> {
        Arc::clone(&self.catalog_root)
    }

    pub fn shared_verified_assets(&self) -> Arc<RwLock<Option<SvgAssetMap>>> {
        Arc::clone(&self.verified_assets)
    }

    pub fn set_root(&self, next: Option<PathBuf>) {
        self.set_verified_assets(next, None);
    }

    pub fn set_verified_assets(&self, next_root: Option<PathBuf>, assets: Option<SvgAssetMap>) {
        let mut root_guard = self
            .catalog_root
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut asset_guard = self
            .verified_assets
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *root_guard = next_root;
        *asset_guard = assets.filter(|m| !m.is_empty());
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
        let cached_lookup = {
            let guard = self
                .verified_assets
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.as_ref().map(|map| map.get(&safe_rel).cloned())
        };
        if let Some(maybe_bytes) = cached_lookup {
            let Some(bytes) = maybe_bytes else {
                return Ok(None);
            };
            let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            if len > MAX_SINGLE_ICON_BYTES {
                return Err(PortError::new(
                    port_error_codes::SIZE_LIMIT,
                    PortErrorCategory::SizeLimit,
                    format!(
                        "SVG icon '{asset_path}' exceeds size limit ({len} > {MAX_SINGLE_ICON_BYTES} bytes)"
                    ),
                    false,
                ));
            }
            return Ok(Some(bytes));
        }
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
        let has_cached = self
            .verified_assets
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|m| !m.is_empty());
        if has_cached {
            return "with-assets";
        }
        match self.current_root() {
            Some(root) if root.join("icons").is_dir() => "with-assets",
            _ => "metadata-only",
        }
    }
}

/// Outbound `CatalogCacheReader` + `CatalogRemoteSyncer` implementation wrapping SSRF-guarded
/// official AWS icon sync and SHA-256 `content_hash` cache verification (`AGENTS.md` §14).
#[derive(Debug, Clone)]
pub struct OfficialCatalogSyncAdapter {
    explicit_dir: Option<PathBuf>,
    shared_icon_root: Arc<RwLock<Option<PathBuf>>>,
    shared_verified_assets: Option<Arc<RwLock<Option<SvgAssetMap>>>>,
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
            shared_verified_assets: None,
            policy_override: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_verified_assets(
        mut self,
        verified_assets: Arc<RwLock<Option<SvgAssetMap>>>,
    ) -> Self {
        self.shared_verified_assets = Some(verified_assets);
        self
    }

    pub fn with_policy_override(
        mut self,
        policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    ) -> Self {
        self.policy_override = policy_override;
        self
    }

    fn update_verified_cache(&self, mode: CatalogAssetMode, assets: &SvgAssetMap) {
        if let Some(ref shared) = self.shared_verified_assets {
            let mut guard = shared
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = (mode == CatalogAssetMode::WithAssets && !assets.is_empty())
                .then(|| assets.clone());
        }
    }

    fn active_policy_override(&self) -> Option<OutboundNetPolicy> {
        self.policy_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn resolve_target_dir(&self) -> Result<PathBuf, PortError> {
        resolve_catalog_dir(self.explicit_dir.as_deref(), &self.shared_icon_root)
    }
}

pub fn resolve_catalog_dir(
    explicit_dir: Option<&Path>,
    shared_icon_root: &Arc<RwLock<Option<PathBuf>>>,
) -> Result<PathBuf, PortError> {
    if let Some(explicit) = explicit_dir {
        return Ok(explicit.to_path_buf());
    }
    let current = shared_icon_root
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

pub fn load_cached_catalog_read_only(
    explicit_dir: Option<&Path>,
    shared_icon_root: &Arc<RwLock<Option<PathBuf>>>,
    shared_verified_assets: Option<&Arc<RwLock<Option<SvgAssetMap>>>>,
) -> Result<Option<CatalogSyncResult>, PortError> {
    let Ok(target_dir) = resolve_catalog_dir(explicit_dir, shared_icon_root) else {
        return Ok(None);
    };
    if !target_dir.join(GENERATED_CATALOG_FILENAME).is_file() {
        return Ok(None);
    }
    let (registry, assets) = load_catalog_with_assets_from_dir(&target_dir)?;
    if let Some(shared) = shared_verified_assets {
        let mut guard = shared
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = (registry.asset_mode() == CatalogAssetMode::WithAssets && !assets.is_empty())
            .then(|| assets.clone());
    }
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

impl CatalogRemoteSyncer for OfficialCatalogSyncAdapter {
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
            sync_official_aws_icons_with_policy(&target_dir, policy_override.as_ref(), cancel)?;

        {
            let mut guard = self
                .shared_icon_root
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = Some(target_dir);
        }
        self.update_verified_cache(registry.asset_mode(), &assets);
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
}

impl CatalogCacheReader for OfficialCatalogSyncAdapter {
    fn load_cached_catalog(&self) -> Result<Option<CatalogSyncResult>, PortError> {
        load_cached_catalog_read_only(
            self.explicit_dir.as_deref(),
            &self.shared_icon_root,
            self.shared_verified_assets.as_ref(),
        )
    }
}

/// Outbound [`CatalogArchiveSyncPort`] parsing local AWS Architecture Icons ZIP archives (`p2a-catalog/archive`),
/// atomically staging into the shared icon cache, and updating verified in-memory SVG assets (`S2-7`, `S5-1`).
#[derive(Debug, Clone)]
pub struct CatalogArchiveSyncAdapter {
    explicit_dir: Option<PathBuf>,
    shared_icon_root: Arc<RwLock<Option<PathBuf>>>,
    shared_verified_assets: Arc<RwLock<Option<SvgAssetMap>>>,
}

impl CatalogArchiveSyncAdapter {
    pub fn new(
        explicit_dir: Option<PathBuf>,
        shared_icon_root: Arc<RwLock<Option<PathBuf>>>,
        shared_verified_assets: Arc<RwLock<Option<SvgAssetMap>>>,
    ) -> Self {
        Self {
            explicit_dir,
            shared_icon_root,
            shared_verified_assets,
        }
    }
}

impl CatalogArchiveSyncPort for CatalogArchiveSyncAdapter {
    fn sync_from_archive_bytes(
        &self,
        archive_bytes: &[u8],
    ) -> Result<CatalogSyncResult, PortError> {
        let provenance = ArchiveProvenance {
            page_url: Some(OFFICIAL_AWS_ICONS_PAGE_URL.to_string()),
            archive_url: None,
            retrieved_at: None,
        };
        let output = parse_aws_icon_zip(archive_bytes, provenance, ArchiveParseOptions::default())
            .map_err(|err| PortError::invalid_input(format!("archive sync failed: {err}")))?;
        let target_dir = resolve_catalog_dir(self.explicit_dir.as_deref(), &self.shared_icon_root)?;
        let unchanged = write_staged_catalog(&target_dir, &output)?;
        let (registry, assets) = load_catalog_with_assets_from_dir(&target_dir)?;
        {
            let mut root_guard = self
                .shared_icon_root
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *root_guard = Some(target_dir.clone());
        }
        {
            let mut asset_guard = self
                .shared_verified_assets
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *asset_guard = (registry.asset_mode() == CatalogAssetMode::WithAssets
                && !assets.is_empty())
            .then(|| assets.clone());
        }
        let catalog = registry.catalog().clone();
        Ok(CatalogSyncResult {
            total_icons: catalog.icons.len(),
            svg_assets_count: assets.len(),
            archive_sha256: catalog.source.archive_sha256.clone(),
            content_hash: catalog.content_hash.clone(),
            release_date: catalog.source.release_date.clone(),
            cache_location: target_dir.display().to_string(),
            asset_mode: registry.asset_mode().as_str().to_string(),
            unchanged,
            catalog,
            assets,
        })
    }
}

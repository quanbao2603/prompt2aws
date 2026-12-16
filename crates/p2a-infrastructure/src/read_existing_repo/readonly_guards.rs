use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use p2a_adapters::catalog_sync::{load_cached_catalog_read_only, SvgAssetMap};
use p2a_ports::{
    CatalogCacheReader, CatalogSyncResult, PortError, WorkspaceIacFileEntry, WorkspaceIacReader,
    WorkspaceIacWriter, WorkspaceLeaseGuard, WorkspaceLeasePort,
};

pub(crate) struct ReadOnlyCatalogSyncGuard {
    explicit_dir: Option<PathBuf>,
    shared_icon_root: Arc<RwLock<Option<PathBuf>>>,
    shared_verified_assets: Option<Arc<RwLock<Option<SvgAssetMap>>>>,
}

impl ReadOnlyCatalogSyncGuard {
    pub(crate) fn new(
        explicit_dir: Option<PathBuf>,
        shared_icon_root: Arc<RwLock<Option<PathBuf>>>,
        shared_verified_assets: Option<Arc<RwLock<Option<SvgAssetMap>>>>,
    ) -> Self {
        Self {
            explicit_dir,
            shared_icon_root,
            shared_verified_assets,
        }
    }
}

impl CatalogCacheReader for ReadOnlyCatalogSyncGuard {
    fn load_cached_catalog(&self) -> Result<Option<CatalogSyncResult>, PortError> {
        load_cached_catalog_read_only(
            self.explicit_dir.as_deref(),
            &self.shared_icon_root,
            self.shared_verified_assets.as_ref(),
        )
    }
}

pub(crate) struct MissingWorkspaceIacGuard;

impl WorkspaceIacReader for MissingWorkspaceIacGuard {
    fn list_iac_files(
        &self,
        _max_files: usize,
        _max_depth: usize,
    ) -> Result<Vec<WorkspaceIacFileEntry>, PortError> {
        Ok(Vec::new())
    }

    fn read_bounded_iac_file(
        &self,
        rel_path: &str,
        _max_bytes: usize,
    ) -> Result<String, PortError> {
        Err(PortError::not_found(format!(
            "workspace directory does not exist; cannot read '{rel_path}'"
        )))
    }
}

impl WorkspaceIacWriter for MissingWorkspaceIacGuard {
    fn write_iac_files_atomic(&self, _files: &[(String, String)]) -> Result<(), PortError> {
        Err(PortError::policy_denied(
            "workspace writes are disabled in read-existing mode",
        ))
    }
}

pub(crate) struct ReadOnlyWorkspaceLeaseManager;

impl WorkspaceLeasePort for ReadOnlyWorkspaceLeaseManager {
    fn try_acquire_write_lease(
        &self,
        _owner: &str,
        _now_epoch_secs: u64,
        _lease_ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, PortError> {
        Err(PortError::policy_denied(
            "workspace write lease is disabled in read-existing mode",
        ))
    }
}

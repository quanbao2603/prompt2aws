use p2a_ports::{
    CancellationCheck, CatalogSyncPort, CatalogSyncResult, PortError, WorkspaceIacFileEntry,
    WorkspaceIacFilePort, WorkspaceLeaseGuard, WorkspaceLeasePort,
};

pub(crate) struct ReadOnlyCatalogSyncGuard;

impl CatalogSyncPort for ReadOnlyCatalogSyncGuard {
    fn sync_official_aws_icons(
        &self,
        _cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncResult, PortError> {
        Err(PortError::policy_denied(
            "catalog sync is disabled in read-existing mode",
        ))
    }

    fn load_cached_catalog(&self) -> Result<Option<CatalogSyncResult>, PortError> {
        Ok(None)
    }
}

pub(crate) struct MissingWorkspaceIacGuard;

impl WorkspaceIacFilePort for MissingWorkspaceIacGuard {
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

    fn write_bounded_iac_file(&self, _rel_path: &str, _content: &str) -> Result<(), PortError> {
        Err(PortError::policy_denied(
            "workspace writes are disabled in read-existing mode",
        ))
    }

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

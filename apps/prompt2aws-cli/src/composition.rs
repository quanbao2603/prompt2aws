//! Single Composition Root bridge for `prompt2aws-cli` (`AGENTS.md` §16.0, `P0-6`, `P1-7`).
//!
//! ONLY this module imports `p2a_infrastructure::AppContainer`.
//! Exposes compile-time separated [`ComputeCliRuntime`], [`ReadOnlyCliRuntime`],
//! [`WritableCliRuntime`], and explicit [`CliOutputWriter`] (`S1-5`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_application::AppServices;
pub(crate) use p2a_infrastructure::{
    default_icon_cache_dir, log_redacted_stderr as redacted_stderr_logger,
};
use p2a_infrastructure::{
    AppContainer, AppContainerConfig, P2aConfig, ReadExistingContainer, ReadExistingDbState,
    WorkspaceBytesWriter, CURRENT_DB_MIGRATION_VERSION,
};

use crate::commands::CliFailure;
pub use crate::composition_access::CliReadAccess;
pub(crate) use crate::composition_opts::build_workspace_inspect_runtime;
pub use crate::composition_opts::{
    build_auth_read_runtime, build_auth_write_runtime, build_compute_runtime,
    build_compute_runtime_with_iac, build_icon_status_runtime, build_icon_sync_runtime,
    build_pricing_sync_runtime, build_read_only_runtime, build_writable_runtime, CliDbState,
};
use crate::composition_opts::{CliDbMeta, CliRuntimeMeta, CliRuntimeOptions, ResolvedCliPaths};
pub use crate::composition_profiles::{
    official_aws_icons_page_url, resolve_default_icon_cache_dir,
};
pub use crate::composition_writer::{build_output_writer, CliOutputWriter};
pub use crate::composition_ws_access::CliWorkspaceReadAccess;

/// Stateless / in-memory compute CLI runtime (zero write methods, zero write container backing).
#[derive(Debug)]
pub struct ComputeCliRuntime {
    services: Arc<AppServices>,
    _backing: ReadExistingContainer,
    meta: CliRuntimeMeta,
}

/// Zero-write read-existing workspace & DB CLI runtime (zero write methods, zero `AppContainer`).
#[derive(Debug)]
pub struct ReadOnlyCliRuntime {
    services: Arc<AppServices>,
    _backing: ReadExistingContainer,
    meta: CliRuntimeMeta,
    db: CliDbMeta,
}

/// Full writable workspace DB, workspace FS, keyring, and catalog-sync CLI runtime.
#[derive(Debug)]
pub struct WritableCliRuntime {
    services: Arc<AppServices>,
    _backing: AppContainer,
    output_writer: CliOutputWriter,
    meta: CliRuntimeMeta,
    db: CliDbMeta,
}

crate::composition_access::impl_cli_read_access!(
    ComputeCliRuntime, ReadOnlyCliRuntime, WritableCliRuntime; services, meta
);
crate::composition_ws_access::impl_cli_workspace_read_access!(
    ReadOnlyCliRuntime, WritableCliRuntime; services, db
);

impl WritableCliRuntime {
    pub fn services(&self) -> &Arc<AppServices> {
        &self.services
    }

    pub fn output_writer(&self) -> &CliOutputWriter {
        &self.output_writer
    }

    pub(crate) fn into_multicall_parts(self) -> (Arc<AppServices>, PathBuf, WorkspaceBytesWriter) {
        (
            self.services,
            self._backing.workspace_root().to_path_buf(),
            self._backing.workspace_bytes_writer(),
        )
    }
}

pub(crate) fn infra_write_bytes(
    parent: &Path,
    rel: &Path,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    AppContainer::write_scoped_bytes_atomic(parent, rel, bytes).map_err(|e| e.to_string())
}

pub(crate) fn infra_write_dir(
    parent: &Path,
    rel: &Path,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    AppContainer::write_scoped_directory_staged(parent, rel, files).map_err(|e| e.to_string())
}

fn map_db_state(state: &ReadExistingDbState) -> CliDbState {
    match *state {
        ReadExistingDbState::Ready { version } => CliDbState::Ready { version },
        ReadExistingDbState::NotInitialized => CliDbState::NotInitialized,
        ReadExistingDbState::MigrationRequired { current, expected } => {
            CliDbState::MigrationRequired { current, expected }
        }
        ReadExistingDbState::FutureMigration { current, expected } => {
            CliDbState::FutureMigration { current, expected }
        }
    }
}

fn prepare_cfg(
    opts: CliRuntimeOptions,
    temp_ws: bool,
) -> Result<(AppContainerConfig, ResolvedCliPaths), CliFailure> {
    let paths = opts.resolve_paths()?;
    let cfg = AppContainerConfig {
        config: P2aConfig {
            workspace_dir: paths.container_workspace(temp_ws && opts.use_in_memory_db),
            db_path: paths.db_path.clone(),
            catalog_dir: paths.catalog_dir.clone(),
            ..P2aConfig::default()
        },
        iac_cli_binary: opts.iac_cli_binary,
        outbound_net_policy_override: None,
        use_in_memory_db: opts.use_in_memory_db,
        use_embedded_catalog_only: opts.use_embedded_catalog_only,
        disable_os_keyring: opts.disable_os_keyring,
    };
    Ok((cfg, paths))
}

fn build_ro(
    opts: CliRuntimeOptions,
) -> Result<(ReadExistingContainer, CliRuntimeMeta, CliDbMeta), CliFailure> {
    let (quiet, use_in_memory) = (opts.quiet, opts.use_in_memory_db);
    let (cfg, paths) = prepare_cfg(opts, false)?;
    let ro = AppContainer::build_read_existing(cfg).map_err(|e| {
        CliFailure::runtime(format!("failed initializing read-existing container: {e}"))
    })?;
    let disk_state = map_db_state(ro.db_state());
    let (meta, db) = paths.into_meta_and_db(&ro.catalog_root, quiet, use_in_memory, disk_state);
    Ok((ro, meta, db))
}

pub(crate) fn build_writable(opts: CliRuntimeOptions) -> Result<WritableCliRuntime, CliFailure> {
    let (quiet, use_in_memory) = (opts.quiet, opts.use_in_memory_db);
    let (cfg, paths) = prepare_cfg(opts, true)?;
    let c = AppContainer::build(cfg).map_err(|e| {
        CliFailure::runtime(format!("failed initializing application container: {e}"))
    })?;
    let output_writer = paths.output_writer();
    let (meta, db) = paths.into_writable_meta_and_db(
        &c.catalog_root,
        quiet,
        use_in_memory,
        CURRENT_DB_MIGRATION_VERSION,
    );
    Ok(WritableCliRuntime {
        services: c.services(),
        _backing: c,
        output_writer,
        meta,
        db,
    })
}

pub(crate) fn build_compute(opts: CliRuntimeOptions) -> Result<ComputeCliRuntime, CliFailure> {
    let (ro, meta, _) = build_ro(opts)?;
    Ok(ComputeCliRuntime {
        services: ro.services(),
        _backing: ro,
        meta,
    })
}

pub(crate) fn build_read_only(opts: CliRuntimeOptions) -> Result<ReadOnlyCliRuntime, CliFailure> {
    let (ro, meta, db) = build_ro(opts)?;
    Ok(ReadOnlyCliRuntime {
        services: ro.services(),
        _backing: ro,
        meta,
        db,
    })
}

#[cfg(test)]
#[path = "composition_runtime_test.rs"]
mod runtime_tests;

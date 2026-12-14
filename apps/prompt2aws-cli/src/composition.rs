//! Single Composition Root bridge for `prompt2aws-cli` (`AGENTS.md` §16.0, `P0-6`, `P1-7`).
//!
//! ONLY this module imports `p2a_infrastructure::AppContainer`. All CLI commands receive
//! `Arc<AppServices>` and never import concrete outbound adapters or persistence directly.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_application::AppServices;
use p2a_infrastructure::{
    default_icon_cache_dir, log_redacted_stderr, write_staged_catalog, AppContainer,
    AppContainerConfig, P2aConfig, ReadExistingContainer, ReadExistingDbState,
    WorkspaceProjectStore, CURRENT_DB_MIGRATION_VERSION, GENERATED_CATALOG_FILENAME,
};
use prompt2aws_mcp::{ExportWriteFn, ToolProfile, ToolToolset};
use prompt2aws_server::cli_args::ServerArgs;
use prompt2aws_server::WorkspaceBytesWriteFn;

use crate::commands::multicall::{execute_mcp_session, execute_serve_session};
use crate::commands::output::{
    preflight_output_path, validate_and_confirm_output, OutputTargetKind,
};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_opts::resolve_runtime_paths;
pub use crate::composition_opts::{CliDbState, CliRuntimeMode, CliRuntimeOptions};
use crate::composition_profiles::sync_icons_with_writer;
pub use crate::composition_profiles::{official_aws_icons_page_url, LocalArchiveSyncSummary};
use crate::composition_ws_fs::{
    canonical_workspace_path, prepare_output_store_parent, read_regular_file_bounded,
    read_workspace_rel_bounded, remove_workspace_rel_if_exists, user_cli_config_candidates,
    validate_workspace_relative_str,
};

impl From<&ReadExistingDbState> for CliDbState {
    fn from(state: &ReadExistingDbState) -> Self {
        match state {
            ReadExistingDbState::Ready { version } => Self::Ready { version: *version },
            ReadExistingDbState::NotInitialized => Self::NotInitialized,
            ReadExistingDbState::MigrationRequired { current, expected } => {
                Self::MigrationRequired {
                    current: *current,
                    expected: *expected,
                }
            }
            ReadExistingDbState::FutureMigration { current, expected } => Self::FutureMigration {
                current: *current,
                expected: *expected,
            },
        }
    }
}

#[derive(Debug)]
enum RuntimeBacking {
    Writable(#[allow(dead_code)] AppContainer),
    ReadExisting(#[allow(dead_code)] ReadExistingContainer),
}

/// Constructed CLI runtime exposing `Arc<AppServices>` and atomic output writers.
#[derive(Debug)]
pub struct CliRuntime {
    pub services: Arc<AppServices>,
    #[allow(dead_code)]
    backing: RuntimeBacking,
    catalog_origin: String,
    #[allow(dead_code)]
    db_state: CliDbState,
    cwd: PathBuf,
    workspace_dir: PathBuf,
    #[allow(dead_code)]
    db_path: PathBuf,
    quiet: bool,
    #[allow(dead_code)]
    mode: CliRuntimeMode,
}

impl CliRuntime {
    pub fn catalog_origin(&self) -> &str {
        &self.catalog_origin
    }
    pub fn is_quiet(&self) -> bool {
        self.quiet
    }
    #[allow(dead_code)]
    pub fn db_state(&self) -> &CliDbState {
        &self.db_state
    }
    #[allow(dead_code)]
    pub fn is_db_ready(&self) -> bool {
        matches!(self.db_state, CliDbState::Ready { .. })
    }
    #[allow(dead_code)]
    pub fn workspace_dir(&self) -> &Path {
        &self.workspace_dir
    }
    #[allow(dead_code)]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn canonical_workspace_dir(&self) -> Result<PathBuf, CliFailure> {
        canonical_workspace_path(&self.cwd, &self.workspace_dir)
    }

    pub fn read_workspace_rel_bounded(
        &self,
        rel_path: &str,
        max_bytes: usize,
        label: &str,
    ) -> Result<Option<String>, CliFailure> {
        read_workspace_rel_bounded(&self.cwd, &self.workspace_dir, rel_path, max_bytes, label)
    }

    pub fn read_first_user_config_bounded(
        &self,
        max_bytes: usize,
    ) -> Result<Option<(PathBuf, String)>, CliFailure> {
        for cand in user_cli_config_candidates() {
            if let Some(raw) =
                read_regular_file_bounded(&self.cwd, &cand, max_bytes, "user CLI config")?
            {
                return Ok(Some((cand, raw)));
            }
        }
        Ok(None)
    }

    pub fn write_workspace_cli_config(
        &self,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, CliFailure> {
        let clean_rel = validate_workspace_relative_str(rel_path, "CLI config")?;
        let target = self.workspace_dir.join(clean_rel);
        self.write_file_atomic(&target, bytes)
    }

    pub fn remove_workspace_cli_config(&self, rel_path: &str) -> Result<bool, CliFailure> {
        remove_workspace_rel_if_exists(&self.cwd, &self.workspace_dir, rel_path, "CLI config")
    }

    pub fn preflight_output_file(&self, target: &Path) -> Result<PathBuf, CliFailure> {
        preflight_output_path(target, &self.cwd, OutputTargetKind::File)
    }

    pub fn preflight_output_dir(&self, target: &Path) -> Result<PathBuf, CliFailure> {
        preflight_output_path(target, &self.cwd, OutputTargetKind::Directory)
    }

    pub fn write_workspace_rel_guarded(
        &self,
        rel_path: &str,
        bytes: &[u8],
        yes: bool,
        always_confirm: bool,
        action_desc: &str,
    ) -> Result<PathBuf, CliFailure> {
        let clean_rel = validate_workspace_relative_str(rel_path, action_desc)?;
        let target = self.workspace_dir.join(clean_rel);
        self.write_file_guarded(&target, bytes, yes, always_confirm, action_desc)
    }

    pub fn prepare_output_file(
        &self,
        target: &Path,
        yes: bool,
        always_confirm: bool,
        action_desc: &str,
    ) -> Result<PathBuf, CliFailure> {
        validate_and_confirm_output(
            target,
            &self.cwd,
            &self.workspace_dir,
            OutputTargetKind::File,
            yes,
            always_confirm,
            action_desc,
        )
    }

    pub fn prepare_output_dir(
        &self,
        target: &Path,
        yes: bool,
        always_confirm: bool,
        action_desc: &str,
    ) -> Result<PathBuf, CliFailure> {
        validate_and_confirm_output(
            target,
            &self.cwd,
            &self.workspace_dir,
            OutputTargetKind::Directory,
            yes,
            always_confirm,
            action_desc,
        )
    }

    fn resolve_output_store_and_rel(
        &self,
        target: &Path,
    ) -> Result<(WorkspaceProjectStore, PathBuf), CliFailure> {
        let (canon_parent, rel) = prepare_output_store_parent(&self.cwd, target)?;
        let scoped = WorkspaceProjectStore::new(&canon_parent).map_err(|err| {
            CliFailure::runtime(format!(
                "failed opening output store '{}': {err}",
                canon_parent.display()
            ))
        })?;
        Ok((scoped, rel))
    }

    pub fn write_file_atomic(&self, target: &Path, bytes: &[u8]) -> Result<PathBuf, CliFailure> {
        let (store, rel) = self.resolve_output_store_and_rel(target)?;
        store.write_bytes_atomic(&rel, bytes).map_err(|err| {
            CliFailure::runtime(format!(
                "failed writing output '{}': {err}",
                target.display()
            ))
        })
    }

    pub fn write_file_guarded(
        &self,
        target: &Path,
        bytes: &[u8],
        yes: bool,
        always_confirm: bool,
        action_desc: &str,
    ) -> Result<PathBuf, CliFailure> {
        let approved = self.prepare_output_file(target, yes, always_confirm, action_desc)?;
        self.write_file_atomic(&approved, bytes)
    }

    pub fn write_directory_staged(
        &self,
        target_dir: &Path,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), CliFailure> {
        let (store, rel) = self.resolve_output_store_and_rel(target_dir)?;
        store.write_directory_staged(&rel, files).map_err(|err| {
            CliFailure::runtime(format!(
                "failed writing staged directory '{}': {err}",
                target_dir.display()
            ))
        })
    }
}

fn read_catalog_root(lock: &std::sync::RwLock<Option<PathBuf>>) -> Option<PathBuf> {
    lock.read().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Builds the single `AppContainer` (or `ReadExistingContainer`) for this CLI invocation.
pub fn build_cli_runtime(opts: CliRuntimeOptions) -> Result<CliRuntime, CliFailure> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))?;
    let paths = resolve_runtime_paths(&cwd, &opts);
    let had_explicit_catalog = paths.catalog_dir.is_some();

    let (container_workspace, use_in_memory_db) = match opts.mode {
        CliRuntimeMode::ComputeOnly => (std::env::temp_dir(), true),
        CliRuntimeMode::ReadExisting | CliRuntimeMode::WorkspaceWrite => {
            (paths.workspace_dir.clone(), false)
        }
    };

    let cfg = P2aConfig {
        workspace_dir: container_workspace,
        db_path: paths.db_path.clone(),
        catalog_dir: paths.catalog_dir.clone(),
        ..P2aConfig::default()
    };
    let mut container_cfg = AppContainerConfig::from_p2a_config(cfg);
    container_cfg.iac_cli_binary = opts.iac_cli_binary;
    container_cfg.use_in_memory_db = use_in_memory_db;
    container_cfg.use_embedded_catalog_only = opts.use_embedded_catalog_only;
    container_cfg.disable_os_keyring = opts.disable_os_keyring;

    let (services, backing, loaded_root, db_state) = match opts.mode {
        CliRuntimeMode::ReadExisting => {
            let ro = AppContainer::build_read_existing(container_cfg).map_err(|err| {
                CliFailure::runtime(format!(
                    "failed initializing read-existing container: {err}"
                ))
            })?;
            let (s, r, d) = (
                ro.services(),
                read_catalog_root(&ro.catalog_root),
                CliDbState::from(ro.db_state()),
            );
            (s, RuntimeBacking::ReadExisting(ro), r, d)
        }
        CliRuntimeMode::ComputeOnly | CliRuntimeMode::WorkspaceWrite => {
            let container = AppContainer::build(container_cfg).map_err(|err| {
                CliFailure::runtime(format!("failed initializing application container: {err}"))
            })?;
            let (s, r) = (
                container.services(),
                read_catalog_root(&container.catalog_root),
            );
            let d = if use_in_memory_db {
                CliDbState::InMemory
            } else {
                CliDbState::Ready {
                    version: CURRENT_DB_MIGRATION_VERSION,
                }
            };
            (s, RuntimeBacking::Writable(container), r, d)
        }
    };

    let catalog_origin = match loaded_root {
        Some(dir) if had_explicit_catalog => format!("explicit directory ({})", dir.display()),
        Some(dir) => format!("local cache ({})", dir.display()),
        None => "embedded metadata snapshot".to_string(),
    };

    Ok(CliRuntime {
        services,
        backing,
        catalog_origin,
        db_state,
        cwd: paths.cwd,
        workspace_dir: paths.workspace_dir,
        db_path: paths.db_path,
        quiet: opts.quiet,
        mode: opts.mode,
    })
}

pub fn resolve_default_icon_cache_dir() -> Result<PathBuf, String> {
    default_icon_cache_dir()
        .ok_or_else(|| "cannot resolve home directory (USERPROFILE/HOME unset)".to_string())
}

/// Resolves the target catalog directory (`Some((dir, is_explicit))`) for `icons status`.
/// Returns `Ok(None)` when neither an explicit `--catalog`/`P2A_CATALOG_DIR` nor a local cache exists.
pub fn resolve_catalog_dir_for_status(
    global: &crate::commands::GlobalCliArgs,
) -> Result<Option<(PathBuf, bool)>, CliFailure> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))?;
    let paths = resolve_runtime_paths(&cwd, &CliRuntimeOptions::compute_only(global));
    if let Some(explicit) = paths.catalog_dir {
        return Ok(Some((explicit, true)));
    }
    if let Some(cache_dir) = default_icon_cache_dir() {
        let gen_file = cache_dir.join(GENERATED_CATALOG_FILENAME);
        if fs::symlink_metadata(&gen_file).is_ok() {
            return Ok(Some((cache_dir, false)));
        }
    }
    Ok(None)
}

pub fn sync_icons_from_local_archive(
    archive_path: &Path,
    target_dir: &Path,
) -> Result<LocalArchiveSyncSummary, String> {
    sync_icons_with_writer(archive_path, target_dir, |dir, output| {
        write_staged_catalog(dir, output).map_err(|e| e.to_string())
    })
}

pub struct McpMulticallConfig {
    pub read_only: bool,
    pub enabled_toolsets: BTreeSet<ToolToolset>,
    pub tool_profile: ToolProfile,
    pub max_active: u16,
    pub deadline_secs: u64,
    pub enable_mcp_apps: bool,
}

fn build_multicall_container(global: &GlobalCliArgs) -> Result<AppContainer, CliFailure> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))?;
    let paths = resolve_runtime_paths(&cwd, &CliRuntimeOptions::workspace_write(global));
    let mut cfg = P2aConfig::default().with_env_overrides();
    cfg.workspace_dir = paths.workspace_dir;
    cfg.db_path = paths.db_path;
    cfg.catalog_dir = paths.catalog_dir;
    AppContainer::build(AppContainerConfig::from_p2a_config(cfg)).map_err(|err| {
        CliFailure::runtime(format!("failed initializing application container: {err}"))
    })
}

/// Runs `prompt2aws mcp` stdio JSON-RPC server through the single CLI composition root (`ADR-021`).
pub fn run_multicall_mcp(
    global: &GlobalCliArgs,
    cfg_in: McpMulticallConfig,
) -> Result<(), CliFailure> {
    let container = build_multicall_container(global)?;
    let ws_fs = container.workspace_fs.clone();
    let ws_root = ws_fs.root().to_path_buf();
    let writer: ExportWriteFn = Arc::new(move |rel, bytes| {
        ws_fs
            .write_bytes_atomic(rel, bytes)
            .map_err(|e| e.to_string())
    });
    execute_mcp_session(container.services(), ws_root, writer, cfg_in)
}

/// Runs `prompt2aws serve` via `prompt2aws_server::run_server_with_services` (`ADR-021`, Gate 2).
pub fn run_multicall_serve(
    global: &GlobalCliArgs,
    server_args: ServerArgs,
) -> Result<(), CliFailure> {
    let _ = prompt2aws_server::preflight_server_startup(&server_args, log_redacted_stderr)
        .map_err(CliFailure::usage)?;
    let container = build_multicall_container(global)?;
    let ws_fs = container.workspace_fs.clone();
    let ws_root = ws_fs.root().to_path_buf();
    let writer: WorkspaceBytesWriteFn = Arc::new(move |rel, bytes| {
        ws_fs
            .write_bytes_atomic(rel, bytes)
            .map_err(|e| e.to_string())
    });
    execute_serve_session(
        server_args,
        container.services(),
        ws_root,
        writer,
        log_redacted_stderr,
    )
}

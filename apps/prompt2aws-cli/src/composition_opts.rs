//! Pure CLI runtime options, path precedence resolution, and DB readiness view (`CLI-0`).
//!
//! Intentionally free of `p2a_infrastructure` imports so `composition.rs` remains the sole
//! composition root allowlisted by Architecture Gate 2.

use std::path::{Path, PathBuf};
use std::sync::RwLock;

use crate::commands::output_prompt::{preflight_output_path, OutputTargetKind};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{
    build_compute, build_read_only, build_writable, ComputeCliRuntime, ReadOnlyCliRuntime,
    WritableCliRuntime,
};
use crate::composition_writer::CliOutputWriter;
use crate::composition_ws_fs::{canonical_workspace_path, read_first_user_config_bounded};

/// Internal composition options selected by typed runtime builders before constructing containers.
#[derive(Debug, Clone, Default)]
pub(crate) struct CliRuntimeOptions {
    pub workspace_dir: Option<PathBuf>,
    pub db_path: Option<PathBuf>,
    pub catalog_dir: Option<PathBuf>,
    pub quiet: bool,
    pub iac_cli_binary: Option<PathBuf>,
    pub use_in_memory_db: bool,
    pub use_embedded_catalog_only: bool,
    pub disable_os_keyring: bool,
}

impl ResolvedCliPaths {
    pub(crate) fn container_workspace(&self, use_temp: bool) -> PathBuf {
        if use_temp {
            std::env::temp_dir()
        } else {
            self.workspace_dir.clone()
        }
    }

    pub(crate) fn output_writer(&self) -> CliOutputWriter {
        CliOutputWriter::new(self.cwd.clone(), self.workspace_dir.clone())
    }

    pub(crate) fn into_meta_and_db(
        self,
        catalog_root: &RwLock<Option<PathBuf>>,
        quiet: bool,
        use_in_memory: bool,
        disk_db_state: CliDbState,
    ) -> (CliRuntimeMeta, CliDbMeta) {
        let db_state = if use_in_memory {
            CliDbState::InMemory
        } else {
            disk_db_state
        };
        build_meta_and_db(self, catalog_root, quiet, db_state)
    }

    pub(crate) fn into_writable_meta_and_db(
        self,
        catalog_root: &RwLock<Option<PathBuf>>,
        quiet: bool,
        use_in_memory: bool,
        migration_version: i64,
    ) -> (CliRuntimeMeta, CliDbMeta) {
        self.into_meta_and_db(
            catalog_root,
            quiet,
            use_in_memory,
            CliDbState::Ready {
                version: migration_version,
            },
        )
    }
}

impl CliRuntimeOptions {
    pub(crate) fn resolve_paths(&self) -> Result<ResolvedCliPaths, CliFailure> {
        let cwd = current_working_dir()?;
        Ok(resolve_runtime_paths(&cwd, self))
    }

    fn from_global(global: &GlobalCliArgs) -> Self {
        Self {
            workspace_dir: global.workspace.clone(),
            db_path: global.db.clone(),
            catalog_dir: global.catalog.clone(),
            quiet: global.suppress_stderr_text(),
            iac_cli_binary: None,
            use_in_memory_db: false,
            use_embedded_catalog_only: false,
            disable_os_keyring: true,
        }
    }

    pub(crate) fn compute_only(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::from_global(global);
        opts.use_in_memory_db = true;
        opts
    }

    pub(crate) fn read_existing(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::from_global(global);
        opts.disable_os_keyring = false;
        opts
    }

    pub(crate) fn workspace_write(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::from_global(global);
        opts.disable_os_keyring = false;
        opts
    }

    pub(crate) fn for_auth_read(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::from_global(global);
        opts.use_in_memory_db = true;
        opts.use_embedded_catalog_only = true;
        opts.disable_os_keyring = false;
        opts
    }

    pub(crate) fn for_auth_write(global: &GlobalCliArgs) -> Self {
        Self::for_auth_read(global)
    }

    pub(crate) fn for_iac(global: &GlobalCliArgs, iac_cli_binary: Option<PathBuf>) -> Self {
        let mut opts = Self::compute_only(global);
        opts.iac_cli_binary = iac_cli_binary;
        opts
    }

    pub(crate) fn for_icon_sync(global: &GlobalCliArgs, target_dir: Option<&Path>) -> Self {
        let mut opts = Self::compute_only(global);
        opts.catalog_dir = target_dir
            .map(Path::to_path_buf)
            .or_else(|| global.catalog.clone());
        opts.use_embedded_catalog_only = true;
        opts
    }

    pub(crate) fn for_icon_status(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::compute_only(global);
        opts.use_embedded_catalog_only = true;
        opts
    }
}

pub(crate) struct ResolvedCliPaths {
    pub(crate) cwd: PathBuf,
    pub(crate) workspace_dir: PathBuf,
    pub(crate) db_path: PathBuf,
    pub(crate) catalog_dir: Option<PathBuf>,
    pub(crate) had_explicit_catalog: bool,
}

fn resolve_against_cwd(cwd: &Path, raw: PathBuf) -> PathBuf {
    if raw.is_absolute() {
        raw
    } else {
        cwd.join(raw)
    }
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Precedence: CLI flag > env (`P2A_WORKSPACE_DIR`, `P2A_DB_PATH`, `P2A_CATALOG_DIR`) > default.
/// Recomputes `db_path` from resolved `workspace_dir` when neither `--db` nor `P2A_DB_PATH` is set.
pub(crate) fn resolve_runtime_paths(cwd: &Path, opts: &CliRuntimeOptions) -> ResolvedCliPaths {
    let workspace_dir = opts
        .workspace_dir
        .clone()
        .or_else(|| non_empty_env("P2A_WORKSPACE_DIR"))
        .map_or_else(|| cwd.to_path_buf(), |p| resolve_against_cwd(cwd, p));
    let db_path = opts
        .db_path
        .clone()
        .or_else(|| non_empty_env("P2A_DB_PATH"))
        .map_or_else(
            || workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite"),
            |p| resolve_against_cwd(cwd, p),
        );
    let catalog_dir = opts
        .catalog_dir
        .clone()
        .or_else(|| non_empty_env("P2A_CATALOG_DIR"))
        .map(|p| resolve_against_cwd(cwd, p));
    let had_explicit_catalog = catalog_dir.is_some();
    ResolvedCliPaths {
        cwd: cwd.to_path_buf(),
        workspace_dir,
        db_path,
        catalog_dir,
        had_explicit_catalog,
    }
}

/// CLI-safe DB readiness view (prevents `p2a_infrastructure` types from leaking outside `composition.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliDbState {
    InMemory,
    Ready { version: i64 },
    NotInitialized,
    MigrationRequired { current: i64, expected: i64 },
    FutureMigration { current: i64, expected: i64 },
}

#[derive(Debug)]
pub(crate) struct CliRuntimeMeta {
    pub(crate) catalog_origin: String,
    pub(crate) cwd: PathBuf,
    pub(crate) workspace_dir: PathBuf,
    pub(crate) quiet: bool,
}

impl CliRuntimeMeta {
    pub(crate) fn canonical_workspace_dir(&self) -> Result<PathBuf, CliFailure> {
        canonical_workspace_path(&self.cwd, &self.workspace_dir)
    }

    pub(crate) fn read_first_user_config_bounded(
        &self,
        max_bytes: usize,
    ) -> Result<Option<(PathBuf, String)>, CliFailure> {
        read_first_user_config_bounded(&self.cwd, max_bytes)
    }

    pub(crate) fn preflight_output_file(&self, target: &Path) -> Result<PathBuf, CliFailure> {
        preflight_output_path(target, &self.cwd, OutputTargetKind::File)
    }

    pub(crate) fn preflight_output_dir(&self, target: &Path) -> Result<PathBuf, CliFailure> {
        preflight_output_path(target, &self.cwd, OutputTargetKind::Directory)
    }
}

#[derive(Debug)]
pub(crate) struct CliDbMeta {
    pub(crate) db_state: CliDbState,
    pub(crate) db_path: PathBuf,
}

pub(crate) fn current_working_dir() -> Result<PathBuf, CliFailure> {
    std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))
}

fn format_catalog_origin(loaded_root: Option<PathBuf>, had_explicit_catalog: bool) -> String {
    match loaded_root {
        Some(dir) if had_explicit_catalog => format!("explicit directory ({})", dir.display()),
        Some(dir) => format!("local cache ({})", dir.display()),
        None => "embedded metadata snapshot".to_string(),
    }
}

pub(crate) fn build_meta_and_db(
    paths: ResolvedCliPaths,
    catalog_root: &RwLock<Option<PathBuf>>,
    quiet: bool,
    db_state: CliDbState,
) -> (CliRuntimeMeta, CliDbMeta) {
    let loaded_root = catalog_root
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let meta = CliRuntimeMeta {
        catalog_origin: format_catalog_origin(loaded_root, paths.had_explicit_catalog),
        cwd: paths.cwd,
        workspace_dir: paths.workspace_dir,
        quiet,
    };
    let db = CliDbMeta {
        db_state,
        db_path: paths.db_path,
    };
    (meta, db)
}

pub fn build_compute_runtime(global: &GlobalCliArgs) -> Result<ComputeCliRuntime, CliFailure> {
    build_compute(CliRuntimeOptions::compute_only(global))
}

pub fn build_compute_runtime_with_iac(
    global: &GlobalCliArgs,
    iac_cli_binary: Option<PathBuf>,
) -> Result<ComputeCliRuntime, CliFailure> {
    build_compute(CliRuntimeOptions::for_iac(global, iac_cli_binary))
}

pub fn build_icon_status_runtime(global: &GlobalCliArgs) -> Result<ComputeCliRuntime, CliFailure> {
    build_compute(CliRuntimeOptions::for_icon_status(global))
}

pub fn build_read_only_runtime(global: &GlobalCliArgs) -> Result<ReadOnlyCliRuntime, CliFailure> {
    build_read_only(CliRuntimeOptions::read_existing(global))
}

pub fn build_auth_read_runtime(global: &GlobalCliArgs) -> Result<ReadOnlyCliRuntime, CliFailure> {
    build_read_only(CliRuntimeOptions::for_auth_read(global))
}

pub fn build_writable_runtime(global: &GlobalCliArgs) -> Result<WritableCliRuntime, CliFailure> {
    build_writable(CliRuntimeOptions::workspace_write(global))
}

pub fn build_auth_write_runtime(global: &GlobalCliArgs) -> Result<WritableCliRuntime, CliFailure> {
    build_writable(CliRuntimeOptions::for_auth_write(global))
}

pub fn build_icon_sync_runtime(
    global: &GlobalCliArgs,
    target_dir: Option<&Path>,
) -> Result<WritableCliRuntime, CliFailure> {
    build_writable(CliRuntimeOptions::for_icon_sync(global, target_dir))
}

pub fn build_pricing_sync_runtime(
    global: &GlobalCliArgs,
) -> Result<WritableCliRuntime, CliFailure> {
    let mut opts = CliRuntimeOptions::compute_only(global);
    opts.use_embedded_catalog_only = true;
    build_writable(opts)
}

pub(crate) fn build_workspace_inspect_runtime(
    workspace_dir: &Path,
) -> Result<ComputeCliRuntime, CliFailure> {
    let mut opts = CliRuntimeOptions::compute_only(&GlobalCliArgs::default());
    opts.workspace_dir = Some(workspace_dir.to_path_buf());
    opts.use_embedded_catalog_only = true;
    opts.quiet = true;
    build_compute(opts)
}

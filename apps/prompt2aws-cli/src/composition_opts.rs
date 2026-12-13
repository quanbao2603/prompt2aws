//! Pure CLI runtime options, path precedence resolution, and DB readiness view (`CLI-0`).
//!
//! Intentionally free of `p2a_infrastructure` imports so `composition.rs` remains the sole
//! composition root allowlisted by Architecture Gate 2.

use std::path::{Path, PathBuf};

use crate::commands::GlobalCliArgs;

/// Execution mode governing persistence, locking, and side-effect guarantees (`CLI-0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CliRuntimeMode {
    #[default]
    ComputeOnly,
    ReadExisting,
    WorkspaceWrite,
}

/// Composition options selected by command handlers before constructing `AppContainer`.
#[derive(Debug, Clone, Default)]
pub struct CliRuntimeOptions {
    pub mode: CliRuntimeMode,
    pub workspace_dir: Option<PathBuf>,
    pub db_path: Option<PathBuf>,
    pub catalog_dir: Option<PathBuf>,
    pub quiet: bool,
    pub iac_cli_binary: Option<PathBuf>,
    pub use_embedded_catalog_only: bool,
    pub disable_os_keyring: bool,
}

impl CliRuntimeOptions {
    fn from_global(mode: CliRuntimeMode, global: &GlobalCliArgs) -> Self {
        Self {
            mode,
            workspace_dir: global.workspace.clone(),
            db_path: global.db.clone(),
            catalog_dir: global.catalog.clone(),
            quiet: global.suppress_stderr_text(),
            iac_cli_binary: None,
            use_embedded_catalog_only: false,
            disable_os_keyring: true,
        }
    }

    pub fn compute_only(global: &GlobalCliArgs) -> Self {
        Self::from_global(CliRuntimeMode::ComputeOnly, global)
    }

    pub fn read_existing(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::from_global(CliRuntimeMode::ReadExisting, global);
        opts.disable_os_keyring = false;
        opts
    }

    pub fn workspace_write(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::from_global(CliRuntimeMode::WorkspaceWrite, global);
        opts.disable_os_keyring = false;
        opts
    }

    pub fn for_auth(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::from_global(CliRuntimeMode::ComputeOnly, global);
        opts.use_embedded_catalog_only = true;
        opts.disable_os_keyring = false;
        opts
    }

    pub fn for_ai(global: &GlobalCliArgs, dry_run: bool) -> Self {
        if dry_run {
            Self::read_existing(global)
        } else {
            Self::workspace_write(global)
        }
    }

    pub fn for_iac(global: &GlobalCliArgs, iac_cli_binary: Option<PathBuf>) -> Self {
        let mut opts = Self::from_global(CliRuntimeMode::ComputeOnly, global);
        opts.iac_cli_binary = iac_cli_binary;
        opts
    }

    pub fn for_icon_sync(global: &GlobalCliArgs, target_dir: Option<&Path>) -> Self {
        let mut opts = Self::from_global(CliRuntimeMode::ComputeOnly, global);
        opts.catalog_dir = target_dir
            .map(Path::to_path_buf)
            .or_else(|| global.catalog.clone());
        opts.use_embedded_catalog_only = true;
        opts
    }

    pub fn for_icon_status(global: &GlobalCliArgs) -> Self {
        let mut opts = Self::from_global(CliRuntimeMode::ComputeOnly, global);
        opts.use_embedded_catalog_only = true;
        opts
    }
}

pub(crate) struct ResolvedCliPaths {
    pub(crate) cwd: PathBuf,
    pub(crate) workspace_dir: PathBuf,
    pub(crate) db_path: PathBuf,
    pub(crate) catalog_dir: Option<PathBuf>,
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
    ResolvedCliPaths {
        cwd: cwd.to_path_buf(),
        workspace_dir,
        db_path,
        catalog_dir,
    }
}

/// CLI-safe DB readiness view (prevents `p2a_infrastructure` types from leaking outside `composition.rs`).
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliDbState {
    InMemory,
    Ready { version: i64 },
    NotInitialized,
    MigrationRequired { current: i64, expected: i64 },
    FutureMigration { current: i64, expected: i64 },
}

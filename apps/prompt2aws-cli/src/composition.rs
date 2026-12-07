//! Single Composition Root bridge for `prompt2aws-cli` (`AGENTS.md` §16.0, `P0-6`, `P1-7`).
//!
//! ONLY this module imports `p2a_infrastructure::AppContainer`. All CLI commands receive
//! `Arc<AppServices>` and never import concrete outbound adapters or persistence directly.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use p2a_application::AppServices;
use p2a_catalog::{
    compute_uncovered_services, parse_aws_icon_zip, ArchiveParseOptions, ArchiveProvenance,
    CatalogRegistry, OFFICIAL_AWS_ICONS_PAGE_URL,
};
use p2a_infrastructure::{
    default_icon_cache_dir, write_staged_catalog, AppContainer, AppContainerConfig, P2aConfig,
    ReadExistingContainer, ReadExistingDbState, WorkspaceProjectStore, WorkspaceWriteLock,
};
use p2a_schema::catalog::CatalogCounts;

use crate::commands::input::resolve_and_check_no_reparse;
use crate::commands::output::{validate_and_confirm_output, OutputTargetKind};
use crate::commands::{CliFailure, GlobalCliArgs};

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
            quiet: global.quiet,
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
}

/// Opaque RAII write lease guard keeping `WorkspaceWriteLock` inside `composition.rs`.
#[derive(Debug)]
pub struct CliWriteLock(#[allow(dead_code)] WorkspaceWriteLock);

struct ResolvedCliPaths {
    cwd: PathBuf,
    workspace_dir: PathBuf,
    db_path: PathBuf,
    catalog_dir: Option<PathBuf>,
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
fn resolve_runtime_paths(cwd: &Path, opts: &CliRuntimeOptions) -> ResolvedCliPaths {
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
    Writable(AppContainer),
    ReadExisting(#[allow(dead_code)] ReadExistingContainer),
}

/// Constructed CLI runtime exposing `Arc<AppServices>`, atomic writers, and write lease locking.
#[derive(Debug)]
pub struct CliRuntime {
    pub services: Arc<AppServices>,
    backing: RuntimeBacking,
    catalog_origin: String,
    #[allow(dead_code)]
    db_state: CliDbState,
    cwd: PathBuf,
    workspace_dir: PathBuf,
    #[allow(dead_code)]
    db_path: PathBuf,
    quiet: bool,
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

    pub fn acquire_write_lock(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<CliWriteLock, CliFailure> {
        let RuntimeBacking::Writable(container) = &self.backing else {
            return Err(CliFailure::runtime(
                "write lock requested outside WorkspaceWrite runtime mode",
            ));
        };
        if self.mode != CliRuntimeMode::WorkspaceWrite {
            return Err(CliFailure::runtime(
                "write lock requested outside WorkspaceWrite runtime mode",
            ));
        }
        let lock = container
            .acquire_write_lock(owner, now_epoch_secs, lease_ttl_secs)
            .map_err(|err| {
                let text = err.to_string();
                if text.contains("PERSISTENCE_LOCK_BUSY") || text.contains("PERSISTENCE_CONFLICT") {
                    CliFailure::conflict(format!("workspace write lock busy: {text}"))
                } else {
                    CliFailure::runtime(format!("failed acquiring workspace lock: {text}"))
                }
            })?;
        Ok(CliWriteLock(lock))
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
        if target
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(CliFailure::runtime(format!(
                "path traversal ('..') is forbidden in output path '{}'",
                target.display()
            )));
        }
        let resolved = resolve_and_check_no_reparse(target, &self.cwd)?;
        if fs::symlink_metadata(&resolved).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(CliFailure::runtime(format!(
                "refusing to write through symlink output path '{}'",
                target.display()
            )));
        }
        let file_name = resolved.file_name().ok_or_else(|| {
            CliFailure::runtime(format!(
                "output path '{}' must include a file or directory name",
                target.display()
            ))
        })?;
        let parent = resolved.parent().ok_or_else(|| {
            CliFailure::runtime(format!(
                "output path '{}' has no parent directory",
                target.display()
            ))
        })?;
        fs::create_dir_all(parent).map_err(|err| {
            CliFailure::runtime(format!(
                "failed creating parent directory '{}': {err}",
                parent.display()
            ))
        })?;
        let canon_parent = fs::canonicalize(parent).map_err(|err| {
            CliFailure::runtime(format!(
                "failed canonicalizing parent directory '{}': {err}",
                parent.display()
            ))
        })?;
        let scoped = WorkspaceProjectStore::new(&canon_parent).map_err(|err| {
            CliFailure::runtime(format!(
                "failed opening output store '{}': {err}",
                parent.display()
            ))
        })?;
        Ok((scoped, PathBuf::from(file_name)))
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
                CliDbState::Ready { version: 6 }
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

#[derive(Debug, Clone)]
pub struct LocalArchiveSyncSummary {
    pub target_dir: PathBuf,
    pub archive_sha256: String,
    pub content_hash: String,
    pub release_date: Option<String>,
    pub counts: CatalogCounts,
    pub svg_assets_count: usize,
    pub uncovered_services: Vec<String>,
    pub unchanged: bool,
}

pub const fn official_aws_icons_page_url() -> &'static str {
    OFFICIAL_AWS_ICONS_PAGE_URL
}

pub fn resolve_default_icon_cache_dir() -> Result<PathBuf, String> {
    default_icon_cache_dir()
        .ok_or_else(|| "cannot resolve home directory (USERPROFILE/HOME unset)".to_string())
}

pub fn sync_icons_from_local_archive(
    archive_path: &Path,
    target_dir: &Path,
) -> Result<LocalArchiveSyncSummary, String> {
    let bytes = fs::read(archive_path).map_err(|err| {
        format!(
            "failed reading local archive '{}': {err}",
            archive_path.display()
        )
    })?;
    let provenance = ArchiveProvenance {
        page_url: Some(OFFICIAL_AWS_ICONS_PAGE_URL.to_string()),
        archive_url: None,
        retrieved_at: None,
    };
    let output = parse_aws_icon_zip(&bytes, provenance, ArchiveParseOptions::default())
        .map_err(|err| format!("archive sync failed: {err}"))?;
    let unchanged = write_staged_catalog(target_dir, &output).map_err(|e| e.to_string())?;
    let embedded = CatalogRegistry::from_embedded()
        .map_err(|err| format!("failed loading curated rules: {err}"))?;
    let uncovered_services = compute_uncovered_services(&output.catalog, embedded.rules());

    Ok(LocalArchiveSyncSummary {
        target_dir: target_dir.to_path_buf(),
        archive_sha256: output.catalog.source.archive_sha256,
        content_hash: output.catalog.content_hash,
        release_date: output.catalog.source.release_date,
        counts: output.catalog.counts,
        svg_assets_count: output.assets.len(),
        uncovered_services,
        unchanged,
    })
}

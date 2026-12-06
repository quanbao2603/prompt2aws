//! Single Composition Root bridge for `prompt2aws-cli` (`AGENTS.md` §16.0, `P0-6`, `P1-7`).
//!
//! ONLY this module (called exclusively by `main.rs`) imports `p2a_infrastructure::AppContainer`.
//! All CLI commands receive `Arc<AppServices>` and never import concrete outbound adapters,
//! persistence implementations, or HTTP clients directly.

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
    WorkspaceProjectStore,
};
use p2a_schema::catalog::CatalogCounts;

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum AiProviderArg {
    Openai,
    #[value(alias = "openai_compatible")]
    OpenaiCompatible,
    #[value(alias = "anthropic_compatible")]
    AnthropicCompatible,
    Gemini,
    Ollama,
    Bedrock,
    Mock,
}

impl AiProviderArg {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::OpenaiCompatible => "openai_compatible",
            Self::AnthropicCompatible => "anthropic_compatible",
            Self::Gemini => "gemini",
            Self::Ollama => "ollama",
            Self::Bedrock => "bedrock",
            Self::Mock => "mock",
        }
    }
}

/// Composition options selected by `main.rs` before constructing the single `AppContainer`.
#[derive(Debug, Clone, Default)]
pub struct CliRuntimeOptions {
    pub catalog_dir: Option<PathBuf>,
    pub iac_cli_binary: Option<PathBuf>,
    pub use_in_memory_db: bool,
    pub use_embedded_catalog_only: bool,
    pub disable_os_keyring: bool,
}

impl CliRuntimeOptions {
    /// Ephemeral read-only runtime (in-memory SQLite, local icon cache -> embedded fallback).
    pub fn read_only(catalog_dir: Option<&Path>) -> Self {
        Self {
            catalog_dir: catalog_dir.map(Path::to_path_buf),
            iac_cli_binary: None,
            use_in_memory_db: true,
            use_embedded_catalog_only: false,
            disable_os_keyring: true,
        }
    }

    /// Runtime for `prompt2aws auth` wiring the OS Keyring + Env layered `SecretStore`.
    pub fn for_auth() -> Self {
        Self {
            catalog_dir: None,
            iac_cli_binary: None,
            use_in_memory_db: true,
            use_embedded_catalog_only: true,
            disable_os_keyring: false,
        }
    }

    /// Runtime for AI `generate` / `edit` (OS Keyring + persistent SQLite/HMAC when committing).
    pub fn for_ai(catalog_dir: Option<&Path>, dry_run: bool) -> Self {
        Self {
            catalog_dir: catalog_dir.map(Path::to_path_buf),
            iac_cli_binary: None,
            use_in_memory_db: dry_run,
            use_embedded_catalog_only: false,
            disable_os_keyring: false,
        }
    }

    /// Runtime for `prompt2aws iac` with an optional allowlisted sandboxed `terraform`/`tofu` CLI.
    pub fn for_iac(iac_cli_binary: Option<PathBuf>) -> Self {
        Self {
            catalog_dir: None,
            iac_cli_binary,
            use_in_memory_db: true,
            use_embedded_catalog_only: false,
            disable_os_keyring: true,
        }
    }

    /// Runtime for official AWS icon synchronization targeting an explicit directory or cache dir.
    pub fn for_icon_sync(target_dir: Option<&Path>) -> Self {
        Self {
            catalog_dir: target_dir.map(Path::to_path_buf),
            iac_cli_binary: None,
            use_in_memory_db: true,
            use_embedded_catalog_only: true,
            disable_os_keyring: true,
        }
    }
}

/// Constructed CLI runtime exposing strictly `Arc<AppServices>`, workspace-safe atomic writers,
/// and catalog origin diagnostics.
#[derive(Debug)]
pub struct CliRuntime {
    pub services: Arc<AppServices>,
    container: AppContainer,
    catalog_origin: String,
}

impl CliRuntime {
    pub fn catalog_origin(&self) -> &str {
        &self.catalog_origin
    }

    /// Validates that a user-supplied output path is non-empty, free of control characters,
    /// contains NO `..` parent traversal segments, and does not traverse symlinks (`P1-5`).
    pub fn validate_output_path(path: &Path) -> Result<(), String> {
        let text = path.to_string_lossy();
        if text.is_empty() || text.chars().any(|c| c.is_control()) {
            return Err(
                "invalid output path: must be non-empty and free of control characters".to_string(),
            );
        }
        for comp in path.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(format!(
                    "path traversal ('..') is forbidden in output path '{}'",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    /// Resolves `(WorkspaceProjectStore, relative_path)` for safe atomic CLI file/directory output:
    /// - Rejects `..`, control chars, and symlink targets.
    /// - Relative paths MUST stay confined inside `container.workspace_fs`.
    /// - Absolute paths inside `container.workspace_fs.root()` route directly through `workspace_fs`.
    /// - Explicit absolute paths outside `workspace_fs` use a parent-scoped `WorkspaceProjectStore`
    ///   so every write still gets CSPRNG `.tmp` + `sync_all` + `.bak` backup/rollback atomicity.
    fn resolve_output_store_and_rel(
        &self,
        target: &Path,
    ) -> Result<(WorkspaceProjectStore, PathBuf), String> {
        Self::validate_output_path(target)?;
        if !target.is_absolute() {
            return Ok((self.container.workspace_fs.clone(), target.to_path_buf()));
        }
        if let Ok(meta) = fs::symlink_metadata(target) {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "refusing to write through symlink output path '{}'",
                    target.display()
                ));
            }
        }
        let Some(file_name) = target.file_name() else {
            return Err(format!(
                "output path '{}' must include a file or directory name",
                target.display()
            ));
        };
        let parent = target
            .parent()
            .ok_or_else(|| format!("output path '{}' has no parent directory", target.display()))?;
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "failed creating parent directory '{}': {err}",
                parent.display()
            )
        })?;
        let canon_parent = fs::canonicalize(parent).map_err(|err| {
            format!(
                "failed canonicalizing parent directory '{}': {err}",
                parent.display()
            )
        })?;
        let ws_root = self.container.workspace_fs.root();
        if let Ok(rel_parent) = canon_parent.strip_prefix(ws_root) {
            let rel = if rel_parent.as_os_str().is_empty() {
                PathBuf::from(file_name)
            } else {
                rel_parent.join(file_name)
            };
            return Ok((self.container.workspace_fs.clone(), rel));
        }
        let scoped = WorkspaceProjectStore::new(&canon_parent)
            .map_err(|err| format!("failed opening output store '{}': {err}", parent.display()))?;
        Ok((scoped, PathBuf::from(file_name)))
    }

    /// Atomically writes bytes to `target` via `WorkspaceProjectStore` (unique CSPRNG `.tmp`,
    /// `sync_all`, `.bak` rollback — never deletes target before rename).
    pub fn write_file_atomic(&self, target: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
        let (store, rel) = self.resolve_output_store_and_rel(target)?;
        store
            .write_bytes_atomic(&rel, bytes)
            .map_err(|err| format!("failed writing output '{}': {err}", target.display()))
    }

    /// Atomically stages and swaps a multi-file directory bundle (e.g. Terraform `.tf` files)
    /// using `AppContainer::write_directory_staged` / `WorkspaceProjectStore::write_directory_staged`.
    pub fn write_directory_staged(
        &self,
        target_dir: &Path,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), String> {
        Self::validate_output_path(target_dir)?;
        if !target_dir.is_absolute() {
            return self
                .container
                .write_directory_staged(target_dir, files)
                .map_err(|err| {
                    format!(
                        "failed writing staged directory '{}': {err}",
                        target_dir.display()
                    )
                });
        }
        let (store, rel) = self.resolve_output_store_and_rel(target_dir)?;
        store.write_directory_staged(&rel, files).map_err(|err| {
            format!(
                "failed writing staged directory '{}': {err}",
                target_dir.display()
            )
        })
    }
}

/// Builds the single `AppContainer` for this CLI invocation and exposes its `Arc<AppServices>`.
pub fn build_cli_runtime(opts: CliRuntimeOptions) -> Result<CliRuntime, String> {
    let mut cfg = P2aConfig::default().with_env_overrides();
    let had_explicit_catalog = opts.catalog_dir.is_some();
    if let Some(dir) = opts.catalog_dir {
        cfg.catalog_dir = Some(dir);
    }
    let mut container_cfg = AppContainerConfig::from_p2a_config(cfg);
    container_cfg.iac_cli_binary = opts.iac_cli_binary;
    container_cfg.use_in_memory_db = opts.use_in_memory_db;
    container_cfg.use_embedded_catalog_only = opts.use_embedded_catalog_only;
    container_cfg.disable_os_keyring = opts.disable_os_keyring;

    let container = AppContainer::build(container_cfg)
        .map_err(|err| format!("failed initializing application container: {err}"))?;

    let loaded_root = container
        .catalog_root
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let catalog_origin = match loaded_root {
        Some(dir) if had_explicit_catalog => format!("explicit directory ({})", dir.display()),
        Some(dir) => format!("local cache ({})", dir.display()),
        None => "embedded metadata snapshot".to_string(),
    };

    Ok(CliRuntime {
        services: container.services(),
        container,
        catalog_origin,
    })
}

/// Summary of an offline `--archive <zip>` catalog sync staged via `p2a-infrastructure`.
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

/// Returns the official AWS Architecture Icons landing URL handled by `CatalogService`.
pub const fn official_aws_icons_page_url() -> &'static str {
    OFFICIAL_AWS_ICONS_PAGE_URL
}

/// Resolves the shared local AWS icon cache directory (`P2A_CACHE_DIR` or `~/.prompt2aws/icons`).
pub fn resolve_default_icon_cache_dir() -> Result<PathBuf, String> {
    default_icon_cache_dir()
        .ok_or_else(|| "cannot resolve home directory (USERPROFILE/HOME unset)".to_string())
}

/// Parses a local offline AWS icon ZIP archive and promotes it atomically with SHA-256 verification.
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

//! Thin Composition Root, configuration, and redacted logging for `prompt2aws` apps (`S2-1`).

pub mod config;
pub mod container;
pub mod container_read_existing;
mod container_shared;
pub mod logging;
mod read_existing_repo;
mod wiring;

pub use config::{P2aConfig, DEFAULT_BIND_HOST, DEFAULT_MAX_BODY_BYTES, DEFAULT_SERVER_PORT};
pub use container::{AppContainer, AppContainerConfig, WorkspaceBytesWriter};
pub use container_read_existing::{ReadExistingContainer, ReadExistingDbState};
pub use logging::log_redacted_stderr;
pub use p2a_application::wrap_profile_tuned_provider;
pub use p2a_persistence::CURRENT_DB_MIGRATION_VERSION;
pub use wiring::InfraError;

/// Canonical filename of the generated catalog manifest inside an icon cache directory.
pub const GENERATED_CATALOG_FILENAME: &str = p2a_adapters::GENERATED_CATALOG_FILENAME;

/// Resolves the default user-local AWS icon cache directory (`~/.prompt2aws/icons`), if available.
pub fn default_icon_cache_dir() -> Option<std::path::PathBuf> {
    p2a_adapters::default_icon_cache_dir()
}

/// Stages, SHA-256 verifies, and atomically promotes a synced catalog directory.
pub fn write_staged_catalog(
    target_dir: &std::path::Path,
    output: &p2a_catalog::SyncedCatalogOutput,
) -> Result<bool, InfraError> {
    Ok(p2a_adapters::write_staged_catalog(target_dir, output)?)
}

/// Best-effort cleanup of abandoned `.p2a-update-stage-*` directories beside the running executable.
pub fn cleanup_stale_update_staging(exe_path: &std::path::Path) {
    p2a_adapters::cleanup_staging_for_executable(exe_path);
}

/// Spawns the freshly swapped executable with the original CLI arguments (zero shell invocation).
pub fn spawn_replacement_executable(
    exe_path: &std::path::Path,
    args: &[std::ffi::OsString],
) -> Result<u32, InfraError> {
    p2a_adapters::spawn_replacement_executable(exe_path, args)
        .map_err(|err| InfraError::Adapter(err.message))
}

//! Pure runtime builder facade and trait re-exports for `prompt2aws-cli`.
//!
//! Intentionally free of `p2a_infrastructure` imports (`Gate 2`) so `composition.rs` remains the
//! sole composition root allowlisted by Architecture Gate 2.

use std::path::{Path, PathBuf};

use crate::cli_types::{CliFailure, GlobalCliArgs};
use crate::composition::{
    build_compute, build_read_only, build_writable, default_icon_cache_dir, make_output_writer,
};
pub use crate::composition::{
    redacted_stderr_logger, CliOutputWriter, CliReadAccess, CliWorkspaceReadAccess,
    ComputeCliRuntime, ReadOnlyCliRuntime, WritableCliRuntime,
};
pub use crate::composition_opts::CliDbState;
use crate::composition_opts::CliRuntimeOptions;
pub use crate::composition_ws_fs::official_aws_icons_page_url;

/// Resolves the default local icon cache directory (`~/.prompt2aws/icons`).
pub fn resolve_default_icon_cache_dir() -> Result<PathBuf, String> {
    default_icon_cache_dir()
        .ok_or_else(|| "cannot resolve home directory (USERPROFILE/HOME unset)".to_string())
}

pub fn build_output_writer(global: &GlobalCliArgs) -> Result<CliOutputWriter, CliFailure> {
    let cwd = crate::composition_opts::current_working_dir()?;
    let paths = crate::composition_opts::resolve_runtime_paths(
        &cwd,
        &CliRuntimeOptions::compute_only(global),
    );
    Ok(make_output_writer_with(paths.cwd, paths.workspace_dir))
}

fn make_output_writer_with(cwd: PathBuf, workspace_dir: PathBuf) -> CliOutputWriter {
    make_output_writer(cwd, workspace_dir)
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

pub fn build_sandbox_runtime(global: &GlobalCliArgs) -> Result<WritableCliRuntime, CliFailure> {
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

#[cfg(test)]
#[path = "composition_runtime_test.rs"]
mod runtime_tests;

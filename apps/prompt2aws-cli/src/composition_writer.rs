//! Bounded atomic file/directory output & workspace-config writer for CLI commands.
//!
//! Intentionally free of `p2a_infrastructure` imports (`Gate 2`): delegates actual scoped atomic
//! writes to `composition::store_write_*`, and never touches or creates `.prompt2aws/*.sqlite`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::commands::output_prompt::{validate_and_confirm_output, OutputTargetKind};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{infra_write_bytes, infra_write_dir};
use crate::composition_opts::{current_working_dir, resolve_runtime_paths, CliRuntimeOptions};
use crate::composition_ws_fs::{
    prepare_output_store_parent, remove_workspace_rel_if_exists, validate_workspace_relative_str,
};

/// Explicit bounded atomic file/directory output & workspace-config writer (never creates SQLite DB).
#[derive(Debug, Clone)]
pub struct CliOutputWriter {
    cwd: PathBuf,
    workspace_dir: PathBuf,
}

impl CliOutputWriter {
    pub(crate) fn new(cwd: PathBuf, workspace_dir: PathBuf) -> Self {
        Self { cwd, workspace_dir }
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

    pub fn write_file_atomic(&self, target: &Path, bytes: &[u8]) -> Result<PathBuf, CliFailure> {
        let (canon_parent, rel) = prepare_output_store_parent(&self.cwd, target)?;
        infra_write_bytes(&canon_parent, &rel, bytes).map_err(|e| {
            CliFailure::runtime(format!("failed writing output '{}': {e}", target.display()))
        })
    }

    pub fn write_directory_staged(
        &self,
        target_dir: &Path,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), CliFailure> {
        let (canon_parent, rel) = prepare_output_store_parent(&self.cwd, target_dir)?;
        infra_write_dir(&canon_parent, &rel, files).map_err(|e| {
            CliFailure::runtime(format!(
                "failed writing staged directory '{}': {e}",
                target_dir.display()
            ))
        })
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
        let approved = self.prepare_output_file(&target, yes, always_confirm, action_desc)?;
        self.write_file_atomic(&approved, bytes)
    }
}

pub fn build_output_writer(global: &GlobalCliArgs) -> Result<CliOutputWriter, CliFailure> {
    let cwd = current_working_dir()?;
    let paths = resolve_runtime_paths(&cwd, &CliRuntimeOptions::compute_only(global));
    Ok(CliOutputWriter::new(paths.cwd, paths.workspace_dir))
}

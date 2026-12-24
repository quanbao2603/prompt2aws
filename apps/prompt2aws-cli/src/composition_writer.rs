//! Bounded atomic file/directory output & workspace-config writer for CLI commands.
//!
//! Intentionally free of `p2a_infrastructure` imports (`Gate 2`): receives injected scoped atomic
//! write function pointers from `composition.rs` (`make_output_writer` / `build_output_writer`),
//! and never touches or creates `.prompt2aws/*.sqlite`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::cli_types::CliFailure;
use crate::composition_ws_fs::{
    prepare_output_store_parent, remove_workspace_rel_if_exists, validate_workspace_relative_str,
};
use crate::output_prompt::{validate_and_confirm_output, OutputTargetKind};

/// Injected scoped atomic byte writer supplied by the single composition root.
pub type ScopedWriteBytesFn = fn(&Path, &Path, &[u8]) -> Result<PathBuf, String>;

/// Injected scoped staged directory writer supplied by the single composition root.
pub type ScopedWriteDirFn = fn(&Path, &Path, &BTreeMap<String, Vec<u8>>) -> Result<(), String>;

/// Explicit bounded atomic file/directory output & workspace-config writer (never creates SQLite DB).
#[derive(Debug, Clone)]
pub struct CliOutputWriter {
    cwd: PathBuf,
    workspace_dir: PathBuf,
    write_bytes: ScopedWriteBytesFn,
    write_dir: ScopedWriteDirFn,
}

impl CliOutputWriter {
    pub(crate) fn new(
        cwd: PathBuf,
        workspace_dir: PathBuf,
        write_bytes: ScopedWriteBytesFn,
        write_dir: ScopedWriteDirFn,
    ) -> Self {
        Self {
            cwd,
            workspace_dir,
            write_bytes,
            write_dir,
        }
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
        (self.write_bytes)(&canon_parent, &rel, bytes).map_err(|e| {
            CliFailure::runtime(format!("failed writing output '{}': {e}", target.display()))
        })
    }

    pub fn write_directory_staged(
        &self,
        target_dir: &Path,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), CliFailure> {
        let (canon_parent, rel) = prepare_output_store_parent(&self.cwd, target_dir)?;
        (self.write_dir)(&canon_parent, &rel, files).map_err(|e| {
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

pub(crate) fn make_output_writer_with(
    cwd: PathBuf,
    workspace_dir: PathBuf,
    write_bytes: ScopedWriteBytesFn,
    write_dir: ScopedWriteDirFn,
) -> CliOutputWriter {
    CliOutputWriter::new(cwd, workspace_dir, write_bytes, write_dir)
}

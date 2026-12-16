//! Interactive TTY confirmation prompts and symlink-safe output path preflight UX.

use std::fs;
use std::io::{self, IsTerminal as _, Write as _};
use std::path::{Component, Path, PathBuf};

use crate::commands::input::{
    is_reparse_or_symlink, is_stdin_consumed, resolve_and_check_no_reparse,
};
use crate::commands::CliFailure;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputTargetKind {
    File,
    Directory,
}

fn canonicalize_with_nonexistent_tail(abs_path: &Path) -> Result<PathBuf, CliFailure> {
    let mut existing = abs_path.to_path_buf();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    let mut base = if existing.exists() {
        fs::canonicalize(&existing).map_err(|err| {
            CliFailure::runtime(format!(
                "failed canonicalizing '{}': {err}",
                existing.display()
            ))
        })?
    } else {
        existing
    };
    for seg in tail.into_iter().rev() {
        base.push(seg);
    }
    Ok(base)
}

/// Prompts on stderr when interactive TTY, or rejects with exit code `4` in non-TTY without `--yes`.
pub fn confirm_or_require_yes(yes: bool, prompt: &str) -> Result<(), CliFailure> {
    if yes {
        return Ok(());
    }
    if is_stdin_consumed() {
        return Err(CliFailure::approval_required(format!(
            "{prompt} requires explicit --yes (stdin already consumed)"
        )));
    }
    if !io::stdin().is_terminal() {
        return Err(CliFailure::approval_required(format!(
            "{prompt} requires explicit --yes in non-interactive mode"
        )));
    }
    eprint!("{prompt} [y/N]: ");
    let _ = io::stderr().flush();
    let mut answer = String::new();
    io::stdin()
        .read_line(&mut answer)
        .map_err(|err| CliFailure::runtime(format!("failed reading confirmation: {err}")))?;
    if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(())
    } else {
        Err(CliFailure::approval_required(
            "operation cancelled by user; target left untouched",
        ))
    }
}

/// Validates output path safety (no `..`, no control chars, no symlink/reparse components,
/// and matching target kind) BEFORE creating any parent/temp directories or prompting.
pub fn preflight_output_path(
    target: &Path,
    cwd: &Path,
    kind: OutputTargetKind,
) -> Result<PathBuf, CliFailure> {
    let raw_str = target.to_string_lossy();
    if raw_str.trim().is_empty() || raw_str.chars().any(|c| c.is_control()) {
        return Err(CliFailure::runtime(
            "invalid output path: must be non-empty and free of control characters",
        ));
    }
    for comp in target.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(CliFailure::runtime(format!(
                "path traversal ('..') is forbidden in output path '{}'",
                target.display()
            )));
        }
    }
    let resolved = resolve_and_check_no_reparse(target, cwd)?;
    if let Ok(meta) = fs::symlink_metadata(&resolved) {
        if is_reparse_or_symlink(&meta) {
            return Err(CliFailure::runtime(format!(
                "refusing to write through symlink/reparse output path '{}'",
                target.display()
            )));
        }
        match kind {
            OutputTargetKind::File if meta.is_dir() => {
                return Err(CliFailure::runtime(format!(
                    "output path '{}' exists and is a directory",
                    target.display()
                )));
            }
            OutputTargetKind::Directory if !meta.is_dir() => {
                return Err(CliFailure::runtime(format!(
                    "output directory '{}' exists and is not a directory",
                    target.display()
                )));
            }
            _ => {}
        }
    }
    canonicalize_with_nonexistent_tail(&resolved)
}

/// Validates output path safety and enforces overwrite / ExternalWrite confirmation.
pub fn validate_and_confirm_output(
    target: &Path,
    cwd: &Path,
    workspace_dir: &Path,
    kind: OutputTargetKind,
    yes: bool,
    always_confirm: bool,
    action_desc: &str,
) -> Result<PathBuf, CliFailure> {
    let resolved = resolve_and_check_no_reparse(target, cwd)?;
    let canon_target = preflight_output_path(target, cwd, kind)?;
    let resolved_ws = if workspace_dir.is_absolute() {
        workspace_dir.to_path_buf()
    } else {
        cwd.join(workspace_dir)
    };
    let canon_ws = canonicalize_with_nonexistent_tail(&resolved_ws)?;
    let is_external = !canon_target.starts_with(&canon_ws);
    let target_exists = fs::symlink_metadata(&resolved).is_ok();

    if is_external || target_exists || always_confirm {
        let prompt = if is_external && target_exists {
            format!(
                "Overwrite existing file/directory outside workspace ('{}')?",
                canon_target.display()
            )
        } else if is_external {
            format!(
                "ExternalWrite: {action_desc} outside workspace to '{}'?",
                canon_target.display()
            )
        } else if target_exists {
            format!("Overwrite existing '{}'?", canon_target.display())
        } else {
            format!("{action_desc} to '{}'?", canon_target.display())
        };
        confirm_or_require_yes(yes, &prompt)?;
    }

    Ok(canon_target)
}

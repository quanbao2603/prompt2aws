//! Bounded, symlink-safe workspace-relative reader and canonical path helpers for `CliRuntime`.
//!
//! Intentionally free of `p2a_infrastructure` imports so `composition.rs` remains the sole
//! composition root allowlisted by Architecture Gate 2. Contains zero filesystem mutations.

use std::fs::{self, File};
use std::io::{ErrorKind, Read as _};
use std::path::{Component, Path, PathBuf};

use crate::commands::input::is_reparse_or_symlink;
use crate::commands::CliFailure;

fn resolve_against_cwd(cwd: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

pub(crate) fn validate_workspace_relative_str(
    rel_path: &str,
    label: &str,
) -> Result<PathBuf, CliFailure> {
    if rel_path.trim().is_empty() || rel_path.chars().any(|c| c.is_control()) {
        return Err(CliFailure::runtime(format!(
            "{label} path must be non-empty and free of control characters"
        )));
    }
    let path = Path::new(rel_path);
    if path.is_absolute() || rel_path.starts_with('/') || rel_path.starts_with('\\') {
        return Err(CliFailure::runtime(format!(
            "{label} path '{rel_path}' must be workspace-relative"
        )));
    }
    let mut clean = PathBuf::new();
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                clean.push(seg);
                has_normal = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CliFailure::runtime(format!(
                    "path traversal rejected in {label} path '{rel_path}'"
                )));
            }
        }
    }
    if !has_normal {
        return Err(CliFailure::runtime(format!(
            "{label} path '{rel_path}' must name a file inside the workspace"
        )));
    }
    Ok(clean)
}

/// Computes the canonicalized workspace path even when the workspace directory has not been created yet.
pub(crate) fn canonical_workspace_path(
    cwd: &Path,
    workspace_dir: &Path,
) -> Result<PathBuf, CliFailure> {
    let abs = resolve_against_cwd(cwd, workspace_dir);
    let mut existing = abs.clone();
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
        let meta = fs::symlink_metadata(&existing).map_err(|err| {
            CliFailure::runtime(format!(
                "failed inspecting workspace path '{}': {err}",
                existing.display()
            ))
        })?;
        if is_reparse_or_symlink(&meta) {
            return Err(CliFailure::runtime(format!(
                "refusing symlink/reparse point in workspace path '{}'",
                existing.display()
            )));
        }
        fs::canonicalize(&existing).map_err(|err| {
            CliFailure::runtime(format!(
                "failed canonicalizing workspace path '{}': {err}",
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

/// Reads a bounded UTF-8 file relative to `workspace_dir` without creating directories or following symlinks.
///
/// Returns `Ok(None)` when the workspace or target file does not exist yet.
pub(crate) fn read_workspace_rel_bounded(
    cwd: &Path,
    workspace_dir: &Path,
    rel_path: &str,
    max_bytes: usize,
    label: &str,
) -> Result<Option<String>, CliFailure> {
    let clean_rel = validate_workspace_relative_str(rel_path, label)?;
    let ws_abs = resolve_against_cwd(cwd, workspace_dir);

    let ws_meta = match fs::symlink_metadata(&ws_abs) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(CliFailure::runtime(format!(
                "cannot access workspace directory '{}': {err}",
                ws_abs.display()
            )));
        }
    };
    if is_reparse_or_symlink(&ws_meta) || !ws_meta.is_dir() {
        return Err(CliFailure::runtime(format!(
            "workspace '{}' must be a regular non-symlink directory",
            ws_abs.display()
        )));
    }
    let canon_ws = fs::canonicalize(&ws_abs).map_err(|err| {
        CliFailure::runtime(format!(
            "failed canonicalizing workspace '{}': {err}",
            ws_abs.display()
        ))
    })?;

    let mut cursor = canon_ws.clone();
    for comp in clean_rel.components() {
        if let Component::Normal(seg) = comp {
            cursor.push(seg);
            match fs::symlink_metadata(&cursor) {
                Ok(meta) => {
                    if is_reparse_or_symlink(&meta) {
                        return Err(CliFailure::runtime(format!(
                            "refusing symlink/reparse point at '{}'",
                            cursor.display()
                        )));
                    }
                }
                Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
                Err(err) => {
                    return Err(CliFailure::runtime(format!(
                        "cannot access {label} '{}': {err}",
                        rel_path
                    )));
                }
            }
        }
    }

    let link_meta = match fs::symlink_metadata(&cursor) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(CliFailure::runtime(format!(
                "cannot access {label} '{}': {err}",
                rel_path
            )));
        }
    };
    if is_reparse_or_symlink(&link_meta) || !link_meta.is_file() {
        return Err(CliFailure::runtime(format!(
            "{label} '{}' must be a regular non-symlink file",
            rel_path
        )));
    }
    let canon_file = fs::canonicalize(&cursor).map_err(|err| {
        CliFailure::runtime(format!("failed canonicalizing {label} '{rel_path}': {err}"))
    })?;
    if !canon_file.starts_with(&canon_ws) {
        return Err(CliFailure::runtime(format!(
            "{label} '{}' escapes workspace root",
            rel_path
        )));
    }

    let file = File::open(&canon_file).map_err(|err| {
        CliFailure::runtime(format!("failed opening {label} '{rel_path}': {err}"))
    })?;
    let handle_meta = file.metadata().map_err(|err| {
        CliFailure::runtime(format!("failed inspecting {label} '{rel_path}': {err}"))
    })?;
    if is_reparse_or_symlink(&handle_meta) || !handle_meta.is_file() {
        return Err(CliFailure::runtime(format!(
            "{label} '{rel_path}' handle is not a regular file"
        )));
    }
    if handle_meta.len() > max_bytes as u64 {
        return Err(CliFailure::runtime(format!(
            "{label} '{rel_path}' exceeds {max_bytes} byte limit ({} > {max_bytes})",
            handle_meta.len()
        )));
    }

    let mut buf = Vec::new();
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| {
            CliFailure::runtime(format!("failed reading {label} '{rel_path}': {err}"))
        })?;
    if buf.len() > max_bytes {
        return Err(CliFailure::runtime(format!(
            "{label} '{rel_path}' exceeds {max_bytes} byte limit"
        )));
    }
    let text = String::from_utf8(buf)
        .map_err(|_| CliFailure::runtime(format!("{label} '{rel_path}' must be valid UTF-8")))?;
    if text.contains('\0') {
        return Err(CliFailure::runtime(format!(
            "{label} '{rel_path}' must not contain NUL bytes"
        )));
    }
    Ok(Some(text))
}

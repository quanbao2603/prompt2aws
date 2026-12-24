//! Bounded, symlink-safe workspace-relative & user-level profile readers and canonical path helpers
//! for CLI runtimes.
//!
//! Intentionally free of `p2a_infrastructure` imports so `composition.rs` remains the sole
//! composition root allowlisted by Architecture Gate 2.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use p2a_catalog::OFFICIAL_AWS_ICONS_PAGE_URL;

use crate::cli_types::CliFailure;
use crate::fs_guard::{
    is_reparse_or_symlink, read_bounded_file_bytes, resolve_and_check_no_reparse,
};

fn non_empty_env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// Candidate user-level CLI config files in priority order (first existing file wins).
pub(crate) fn user_cli_config_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(xdg) = non_empty_env_dir("XDG_CONFIG_HOME") {
        out.push(xdg.join("prompt2aws").join("config.toml"));
    }
    if let Some(home) = non_empty_env_dir("HOME") {
        out.push(home.join(".config").join("prompt2aws").join("config.toml"));
        out.push(home.join(".prompt2aws").join("config.toml"));
    }
    if let Some(appdata) = non_empty_env_dir("APPDATA") {
        out.push(appdata.join("prompt2aws").join("config.toml"));
    }
    if let Some(up) = non_empty_env_dir("USERPROFILE") {
        out.push(up.join(".config").join("prompt2aws").join("config.toml"));
        out.push(up.join(".prompt2aws").join("config.toml"));
    }
    out
}

/// Reads an arbitrary bounded UTF-8 regular file without following symlinks (`Ok(None)` if absent).
pub(crate) fn read_regular_file_bounded(
    cwd: &Path,
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<Option<String>, CliFailure> {
    let resolved = resolve_and_check_no_reparse(path, cwd)?;
    if let Err(err) = fs::symlink_metadata(&resolved) {
        if err.kind() == ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(CliFailure::runtime(format!(
            "cannot access {label} '{}': {err}",
            path.display()
        )));
    }
    let buf = read_bounded_file_bytes(&resolved, max_bytes, label)?;
    let text = String::from_utf8(buf).map_err(|_| {
        CliFailure::runtime(format!("{label} '{}' must be valid UTF-8", path.display()))
    })?;
    if text.contains('\0') {
        return Err(CliFailure::runtime(format!(
            "{label} '{}' must not contain NUL bytes",
            path.display()
        )));
    }
    Ok(Some(text))
}

/// Removes an existing non-symlink workspace-relative file if present (`Gate 4A` delegation).
pub(crate) fn remove_workspace_rel_if_exists(
    cwd: &Path,
    workspace_dir: &Path,
    rel_path: &str,
    label: &str,
) -> Result<bool, CliFailure> {
    let clean_rel = validate_workspace_relative_str(rel_path, label)?;
    let ws_abs = resolve_against_cwd(cwd, workspace_dir);
    let target = ws_abs.join(clean_rel);
    let _ = resolve_and_check_no_reparse(&target, cwd)?;
    match fs::symlink_metadata(&target) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) || !meta.is_file() {
                return Err(CliFailure::runtime(format!(
                    "refusing to remove non-regular/symlink {label} '{}'",
                    target.display()
                )));
            }
            fs::remove_file(&target).map_err(|err| {
                CliFailure::runtime(format!(
                    "failed removing {label} '{}': {err}",
                    target.display()
                ))
            })?;
            Ok(true)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(CliFailure::runtime(format!(
            "cannot access {label} '{}': {err}",
            target.display()
        ))),
    }
}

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

pub(crate) fn prepare_output_store_parent(
    cwd: &Path,
    target: &Path,
) -> Result<(PathBuf, PathBuf), CliFailure> {
    if target
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(CliFailure::runtime(format!(
            "path traversal ('..') is forbidden in output path '{}'",
            target.display()
        )));
    }
    let resolved = resolve_and_check_no_reparse(target, cwd)?;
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
    Ok((canon_parent, PathBuf::from(file_name)))
}

pub(crate) fn read_first_user_config_bounded(
    cwd: &Path,
    max_bytes: usize,
) -> Result<Option<(PathBuf, String)>, CliFailure> {
    for cand in user_cli_config_candidates() {
        if let Some(raw) = read_regular_file_bounded(cwd, &cand, max_bytes, "user CLI config")? {
            return Ok(Some((cand, raw)));
        }
    }
    Ok(None)
}

pub const GLOBAL_PROFILES_REL: &str = "profiles.json";
pub const MAX_GLOBAL_PROFILES_BYTES: usize = 128 * 1024;

pub(crate) fn user_prompt2aws_dir() -> Result<PathBuf, CliFailure> {
    for key in ["PROMPT2AWS_HOME", "HOME", "USERPROFILE"] {
        if let Some(val) = std::env::var_os(key).filter(|v| !v.is_empty()) {
            let root = PathBuf::from(val);
            return Ok(if key == "PROMPT2AWS_HOME" {
                root
            } else {
                root.join(".prompt2aws")
            });
        }
    }
    Err(CliFailure::runtime(
        "cannot resolve home directory (PROMPT2AWS_HOME/HOME/USERPROFILE unset)",
    ))
}

pub(crate) fn read_global_profiles_json(
    cwd: &Path,
) -> Result<Option<(PathBuf, String)>, CliFailure> {
    let dir = user_prompt2aws_dir()?;
    let file = dir.join(GLOBAL_PROFILES_REL);
    if fs::symlink_metadata(&dir).is_ok_and(|m| is_reparse_or_symlink(&m) || !m.is_dir()) {
        return Err(CliFailure::runtime(format!(
            "refusing symlink/non-directory global profile dir '{}'",
            dir.display()
        )));
    }
    let raw = read_regular_file_bounded(
        cwd,
        &file,
        MAX_GLOBAL_PROFILES_BYTES,
        "global model profiles",
    )?;
    Ok(raw.map(|text| (file, text)))
}

pub(crate) fn ensure_dir_no_symlink(dir: &Path, label: &str) -> Result<PathBuf, CliFailure> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) || !meta.is_dir() {
                return Err(CliFailure::runtime(format!(
                    "refusing symlink or non-directory {label} '{}'",
                    dir.display()
                )));
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|e| {
                CliFailure::runtime(format!("failed creating {label} '{}': {e}", dir.display()))
            })?;
        }
        Err(err) => {
            return Err(CliFailure::runtime(format!(
                "failed inspecting {label} '{}': {err}",
                dir.display()
            )));
        }
    }
    fs::canonicalize(dir).map_err(|err| {
        CliFailure::runtime(format!(
            "failed canonicalizing {label} '{}': {err}",
            dir.display()
        ))
    })
}

pub(crate) fn ensure_global_profiles_path() -> Result<PathBuf, CliFailure> {
    let dir = ensure_dir_no_symlink(&user_prompt2aws_dir()?, "global ~/.prompt2aws directory")?;
    let target = dir.join(GLOBAL_PROFILES_REL);
    if fs::symlink_metadata(&target).is_ok_and(|m| is_reparse_or_symlink(&m)) {
        return Err(CliFailure::runtime(format!(
            "refusing symlink global profiles file '{}'",
            target.display()
        )));
    }
    Ok(target)
}

pub const fn official_aws_icons_page_url() -> &'static str {
    OFFICIAL_AWS_ICONS_PAGE_URL
}

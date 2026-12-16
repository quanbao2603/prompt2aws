//! Symlink-safe user-level `~/.prompt2aws/profiles.json` store for cross-workspace
//! global model profiles (`P2-2`), plus bounded `doctor --fix` directory helpers.
//!
//! Zero `p2a_infrastructure` imports; isolated outside `commands/` to satisfy Gate 4A.

use std::fs;
use std::path::{Path, PathBuf};

use p2a_catalog::OFFICIAL_AWS_ICONS_PAGE_URL;

use crate::commands::input::is_reparse_or_symlink;
use crate::commands::CliFailure;
use crate::composition_ws_fs::read_regular_file_bounded;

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
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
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

pub fn resolve_default_icon_cache_dir() -> Result<PathBuf, String> {
    crate::composition::default_icon_cache_dir()
        .ok_or_else(|| "cannot resolve home directory (USERPROFILE/HOME unset)".to_string())
}

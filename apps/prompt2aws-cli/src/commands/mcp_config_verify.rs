//! Read-only filesystem metadata & containment checks for `mcp-config --verify` (`C2-5`).
//!
//! Strictly ZERO subprocess execution: always reports
//! `"verification_mode": "filesystem_check_only"`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::commands::input::{is_reparse_or_symlink, resolve_and_check_no_reparse};
use crate::commands::CliFailure;

fn candidate_mcp_binary_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["prompt2aws-mcp.exe", "prompt2aws-mcp"]
    }
    #[cfg(not(windows))]
    {
        &["prompt2aws-mcp"]
    }
}

fn check_regular_non_symlink(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) {
                Err("symlink_rejected".to_string())
            } else if meta.is_file() && path.is_file() {
                Ok(true)
            } else {
                Ok(false)
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("unreadable: {err}")),
    }
}

/// Resolves `prompt2aws-mcp` adjacent to `current_exe()` or on `PATH` using read-only FS metadata.
pub(super) fn auto_discover_mcp_binary() -> Option<String> {
    let names = candidate_mcp_binary_names();
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        for name in names {
            let cand = exe_dir.join(name);
            if matches!(check_regular_non_symlink(&cand), Ok(true)) {
                return Some(cand.display().to_string());
            }
        }
    }
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in names {
            let cand = dir.join(name);
            if matches!(check_regular_non_symlink(&cand), Ok(true)) {
                return Some(cand.display().to_string());
            }
        }
    }
    None
}

fn verify_binary_command(command: &str, cwd: &Path) -> (bool, serde_json::Value) {
    let has_sep =
        command.contains('/') || command.contains('\\') || Path::new(command).is_absolute();
    if !has_sep {
        if command == "prompt2aws-mcp" {
            if let Some(found) = auto_discover_mcp_binary() {
                return (
                    true,
                    serde_json::json!({
                        "command": command,
                        "resolved_path": found,
                        "status": "found",
                        "is_regular_file": true,
                        "is_symlink_or_reparse": false,
                    }),
                );
            }
            return (
                false,
                serde_json::json!({
                    "command": command,
                    "status": "not_found",
                    "is_regular_file": false,
                    "is_symlink_or_reparse": false,
                }),
            );
        }
        return (
            false,
            serde_json::json!({
                "command": command,
                "status": "not_found",
                "is_regular_file": false,
                "is_symlink_or_reparse": false,
            }),
        );
    }

    let path = Path::new(command);
    match resolve_and_check_no_reparse(path, cwd) {
        Err(err) => (
            false,
            serde_json::json!({
                "command": command,
                "status": "symlink_rejected",
                "is_regular_file": false,
                "is_symlink_or_reparse": true,
                "error": err.message,
            }),
        ),
        Ok(resolved) => match check_regular_non_symlink(&resolved) {
            Ok(true) => (
                true,
                serde_json::json!({
                    "command": command,
                    "resolved_path": resolved,
                    "status": "found",
                    "is_regular_file": true,
                    "is_symlink_or_reparse": false,
                }),
            ),
            Ok(false) => (
                false,
                serde_json::json!({
                    "command": command,
                    "resolved_path": resolved,
                    "status": "not_found",
                    "is_regular_file": false,
                    "is_symlink_or_reparse": false,
                }),
            ),
            Err(reason) => (
                false,
                serde_json::json!({
                    "command": command,
                    "resolved_path": resolved,
                    "status": "symlink_rejected",
                    "is_regular_file": false,
                    "is_symlink_or_reparse": reason == "symlink_rejected",
                    "error": reason,
                }),
            ),
        },
    }
}

fn verify_dir_safe(path: &Path, cwd: &Path, required_exist: bool) -> (bool, serde_json::Value) {
    if let Err(err) = resolve_and_check_no_reparse(path, cwd) {
        return (
            false,
            serde_json::json!({
                "path": path,
                "status": "symlink_rejected",
                "error": err.message,
            }),
        );
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if is_reparse_or_symlink(&meta) => (
            false,
            serde_json::json!({
                "path": path,
                "status": "symlink_rejected",
            }),
        ),
        Ok(meta) if !meta.is_dir() => (
            false,
            serde_json::json!({
                "path": path,
                "status": "not_a_directory",
            }),
        ),
        Ok(_) => (
            true,
            serde_json::json!({
                "path": path,
                "status": "ok",
            }),
        ),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && !required_exist => (
            true,
            serde_json::json!({
                "path": path,
                "status": "not_initialized",
            }),
        ),
        Err(err) => (
            false,
            serde_json::json!({
                "path": path,
                "status": "not_found",
                "error": err.to_string(),
            }),
        ),
    }
}

pub(super) fn build_verify_report(
    client_id: &str,
    command: &str,
    workspace_dir: &Path,
    db_path: &Path,
    catalog_dir: Option<&PathBuf>,
    cwd: &Path,
    config_payload: serde_json::Value,
) -> Result<(bool, serde_json::Value), CliFailure> {
    let (bin_ok, bin_json) = verify_binary_command(command, cwd);
    let (ws_ok, ws_json) = verify_dir_safe(workspace_dir, cwd, false);
    let db_symlink_ok = resolve_and_check_no_reparse(db_path, cwd).is_ok()
        && fs::symlink_metadata(db_path)
            .map(|m| !is_reparse_or_symlink(&m))
            .unwrap_or(true);
    let db_contained = db_path.starts_with(workspace_dir);
    let (cat_ok, cat_json) = match catalog_dir {
        Some(cat) => verify_dir_safe(cat, cwd, true),
        None => (true, serde_json::json!({ "status": "not_configured" })),
    };
    let ok = bin_ok && ws_ok && db_symlink_ok && cat_ok;

    let report = serde_json::json!({
        "verification_mode": "filesystem_check_only",
        "subprocesses_executed": 0,
        "ok": ok,
        "client": client_id,
        "checks": {
            "binary": bin_json,
            "workspace": ws_json,
            "db": {
                "path": db_path,
                "symlink_safe": db_symlink_ok,
                "contained_in_workspace": db_contained,
            },
            "catalog": cat_json,
        },
        "config": config_payload,
    });
    Ok((ok, report))
}

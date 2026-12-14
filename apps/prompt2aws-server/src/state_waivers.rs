//! Bounded, symlink-safe atomic waiver reader/writer for `governance.default_waivers_file` (`W-P2-1`).
//!
//! Lives outside `src/routes/` (`Gate 4`) and stays strictly within `canon_root`.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use p2a_application::{
    parse_trusted_waivers_str, validate_and_redact_waivers, PolicyWaiver, MAX_WAIVERS_FILE_BYTES,
    WAIVERS_SCHEMA_VERSION,
};

use crate::dto::ApiError;
use crate::runtime_descriptor::is_reparse_or_symlink;
use crate::state_policy::{inspect_non_symlink_root, read_bounded_regular_utf8};

#[derive(Debug, Clone)]
pub struct WorkspaceWaiversSnapshot {
    pub configured: bool,
    pub default_waivers_file: Option<String>,
    pub file_exists: bool,
    pub waivers: Vec<PolicyWaiver>,
}

fn perr(status: StatusCode, code: &'static str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, code, msg.into(), false)
}

fn f_err(code: &'static str, msg: impl Into<String>) -> ApiError {
    perr(StatusCode::FORBIDDEN, code, msg)
}

fn w_err(msg: impl std::fmt::Display) -> ApiError {
    perr(
        StatusCode::INTERNAL_SERVER_ERROR,
        "WAIVER_WRITE_FAILED",
        msg.to_string(),
    )
}

fn resolve_safe_waiver_path(
    workspace_root: &Path,
    rel_path: &str,
    create_parents: bool,
) -> Result<(PathBuf, PathBuf, bool), ApiError> {
    let canon_root = inspect_non_symlink_root(workspace_root).map_err(|(c, m)| f_err(c, m))?;
    let trimmed = rel_path.trim();
    if trimmed.is_empty()
        || trimmed.starts_with(['/', '\\'])
        || trimmed.contains(':')
        || trimmed.contains('\0')
    {
        return Err(f_err(
            "WORKSPACE_POLICY_FAIL_CLOSED",
            "default_waivers_file must be a workspace-relative path",
        ));
    }
    let segs: Vec<&str> = trimmed
        .split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segs.is_empty() || segs.contains(&"..") {
        return Err(f_err(
            "WORKSPACE_POLICY_FAIL_CLOSED",
            "default_waivers_file must not traverse outside workspace root",
        ));
    }
    let (file_seg, dir_segs) = segs.split_last().ok_or_else(|| {
        f_err(
            "WORKSPACE_POLICY_FAIL_CLOSED",
            "invalid default_waivers_file",
        )
    })?;
    let lower = file_seg.to_ascii_lowercase();
    if !(lower.ends_with(".yaml") || lower.ends_with(".yml") || lower.ends_with(".json")) {
        return Err(perr(
            StatusCode::BAD_REQUEST,
            "INVALID_WAIVER_PATH",
            "default_waivers_file must end with .yaml, .yml, or .json",
        ));
    }

    let mut cursor = canon_root.clone();
    for seg in dir_segs {
        cursor.push(seg);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) if is_reparse_or_symlink(&meta) || !meta.is_dir() => {
                return Err(f_err(
                    "WORKSPACE_POLICY_SYMLINK_REJECTED",
                    "waivers directory must not be a symlink or reparse point",
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if !create_parents {
                    return Ok((canon_root, cursor.join(file_seg), false));
                }
                fs::create_dir(&cursor)
                    .map_err(|e| w_err(format!("failed creating waivers dir: {e}")))?;
                let meta = fs::symlink_metadata(&cursor)
                    .map_err(|e| f_err("WORKSPACE_POLICY_FAIL_CLOSED", e.to_string()))?;
                if is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    return Err(f_err(
                        "WORKSPACE_POLICY_SYMLINK_REJECTED",
                        "created waivers directory is invalid",
                    ));
                }
            }
            Err(err) => {
                return Err(f_err(
                    "WORKSPACE_POLICY_FAIL_CLOSED",
                    format!("failed inspecting waivers dir: {err}"),
                ))
            }
        }
    }

    let canon_parent = fs::canonicalize(&cursor)
        .map_err(|e| f_err("WORKSPACE_POLICY_FAIL_CLOSED", e.to_string()))?;
    if !canon_parent.starts_with(&canon_root) {
        return Err(f_err(
            "WORKSPACE_POLICY_SYMLINK_REJECTED",
            "waivers directory escapes workspace root",
        ));
    }
    let target = canon_parent.join(file_seg);
    let exists = match fs::symlink_metadata(&target) {
        Ok(meta) if is_reparse_or_symlink(&meta) || !meta.is_file() => {
            return Err(f_err(
                "WORKSPACE_POLICY_SYMLINK_REJECTED",
                "waivers file must be a regular non-symlink file",
            ));
        }
        Ok(_) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => {
            return Err(f_err(
                "WORKSPACE_POLICY_FAIL_CLOSED",
                format!("failed inspecting waivers file: {err}"),
            ))
        }
    };
    Ok((canon_parent, target, exists))
}

pub fn read_bounded_waivers(
    workspace_root: &Path,
    rel_path: &str,
) -> Result<(bool, Vec<PolicyWaiver>), ApiError> {
    let (_parent, target, exists) = resolve_safe_waiver_path(workspace_root, rel_path, false)?;
    if !exists {
        return Ok((false, Vec::new()));
    }
    let raw = read_bounded_regular_utf8(&target, MAX_WAIVERS_FILE_BYTES, "waivers file")
        .map_err(|(c, m)| f_err(c, m))?;
    Ok((
        true,
        parse_trusted_waivers_str(&raw).map_err(ApiError::from_app)?,
    ))
}

fn render_waivers_payload(rel_path: &str, waivers: &[PolicyWaiver]) -> Result<String, ApiError> {
    let is_json = rel_path.trim().to_ascii_lowercase().ends_with(".json");
    let rendered = if is_json {
        serde_json::to_string_pretty(
            &serde_json::json!({ "schema_version": WAIVERS_SCHEMA_VERSION, "waivers": waivers }),
        )
        .map_err(|e| {
            perr(
                StatusCode::INTERNAL_SERVER_ERROR,
                "SERIALIZE_ERROR",
                e.to_string(),
            )
        })?
    } else if waivers.is_empty() {
        format!("schema_version: {WAIVERS_SCHEMA_VERSION}\nwaivers: []\n")
    } else {
        let mut out = format!("schema_version: {WAIVERS_SCHEMA_VERSION}\nwaivers:\n");
        for w in waivers {
            let wid = serde_json::to_string(&w.waiver_id).unwrap_or_default();
            let fid = serde_json::to_string(&w.finding_id).unwrap_or_default();
            let reason = serde_json::to_string(&w.reason).unwrap_or_default();
            let owner = serde_json::to_string(&w.owner).unwrap_or_default();
            let approved_by = serde_json::to_string(&w.approved_by).unwrap_or_default();
            out.push_str(&format!(
                "  - waiver_id: {wid}\n    finding_id: {fid}\n    reason: {reason}\n    owner: {owner}\n    created_at_epoch_secs: {}\n    expires_at_epoch_secs: {}\n    approved_by: {approved_by}\n    source_revision: {}\n",
                w.created_at_epoch_secs, w.expires_at_epoch_secs, w.source_revision
            ));
        }
        out
    };
    if rendered.len() > MAX_WAIVERS_FILE_BYTES {
        return Err(perr(
            StatusCode::BAD_REQUEST,
            "WAIVER_FILE_TOO_LARGE",
            format!("rendered waivers file exceeds {MAX_WAIVERS_FILE_BYTES} byte limit"),
        ));
    }
    let _ = parse_trusted_waivers_str(&rendered).map_err(ApiError::from_app)?;
    Ok(rendered)
}

pub fn write_waivers_atomic(
    workspace_root: &Path,
    rel_path: &str,
    waivers: Vec<PolicyWaiver>,
    nonce: &str,
) -> Result<Vec<PolicyWaiver>, ApiError> {
    let cleaned = validate_and_redact_waivers(waivers).map_err(ApiError::from_app)?;
    let rendered = render_waivers_payload(rel_path, &cleaned)?;
    let (parent, target, _exists) = resolve_safe_waiver_path(workspace_root, rel_path, true)?;
    let tmp = parent.join(format!(".p2a_waivers_{nonce}.tmp"));
    let write_res: Result<(), ApiError> = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(w_err)?;
        file.write_all(rendered.as_bytes()).map_err(w_err)?;
        file.sync_all().map_err(w_err)?;
        drop(file);
        fs::rename(&tmp, &target).map_err(w_err)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res?;
    Ok(cleaned)
}

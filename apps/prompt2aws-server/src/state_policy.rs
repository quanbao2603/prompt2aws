//! Bounded, fail-closed workspace policy loader for `.prompt2aws/mcp-policy.yaml` (`W-P1-5`).
//!
//! Security & consistency invariants:
//! - Rejects symlinks and NTFS reparse points at workspace root, `.prompt2aws`, and `mcp-policy.yaml`.
//! - Enforces `MAX_WORKSPACE_POLICY_BYTES` bounded reads and `WorkspacePolicySpec::parse_yaml`.
//! - Absent at startup -> `Absent` (`None`, legacy pass-through).
//! - Malformed / duplicate keys / unsupported version / symlink -> fail closed (`403`).
//! - Sticky fail-closed: once a valid policy has been loaded on this `ServerState`, deleting or
//!   corrupting it later NEVER reverts to permissive `Absent` (`W-P1-5`).

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use p2a_application::{WorkspacePolicySpec, MAX_WORKSPACE_POLICY_BYTES, WORKSPACE_POLICY_REL_PATH};

use crate::dto::ApiError;
use crate::runtime_descriptor::is_reparse_or_symlink;

#[derive(Debug, Clone)]
pub enum WorkspacePolicyOutcome {
    Absent,
    Loaded { spec: WorkspacePolicySpec },
    FailedClosed { code: &'static str, message: String },
}

#[derive(Debug, Default)]
pub struct WorkspacePolicyTracker {
    workspace_root: Option<PathBuf>,
    had_loaded_policy: bool,
    last_outcome: Option<WorkspacePolicyOutcome>,
}

impl WorkspacePolicyTracker {
    pub fn set_workspace_root(&mut self, root: PathBuf) {
        self.workspace_root = Some(root);
        let _ = self.refresh_and_resolve();
    }

    pub fn resolve_snapshot(
        &mut self,
    ) -> Result<(Option<PathBuf>, WorkspacePolicyOutcome), ApiError> {
        let root = self.workspace_root.clone();
        let outcome = self.refresh_and_resolve()?;
        Ok((root, outcome))
    }

    pub fn refresh_and_resolve(&mut self) -> Result<WorkspacePolicyOutcome, ApiError> {
        let Some(ref root) = self.workspace_root else {
            return Ok(WorkspacePolicyOutcome::Absent);
        };
        match read_workspace_policy_bounded(root) {
            Ok(Some(raw)) => match WorkspacePolicySpec::parse_yaml(&raw) {
                Ok(spec) => {
                    self.had_loaded_policy = true;
                    let outcome = WorkspacePolicyOutcome::Loaded { spec };
                    self.last_outcome = Some(outcome.clone());
                    Ok(outcome)
                }
                Err(err) => {
                    let msg = format!("workspace policy fail-closed: {err}");
                    let outcome = WorkspacePolicyOutcome::FailedClosed {
                        code: "WORKSPACE_POLICY_FAIL_CLOSED",
                        message: msg.clone(),
                    };
                    self.last_outcome = Some(outcome);
                    Err(ApiError::new(
                        StatusCode::FORBIDDEN,
                        "WORKSPACE_POLICY_FAIL_CLOSED",
                        msg,
                        false,
                    ))
                }
            },
            Ok(None) => {
                if self.had_loaded_policy {
                    let msg = "workspace policy file was removed after load; failing closed instead of reverting to permissive defaults".to_string();
                    self.last_outcome = Some(WorkspacePolicyOutcome::FailedClosed {
                        code: "WORKSPACE_POLICY_FAIL_CLOSED",
                        message: msg.clone(),
                    });
                    Err(ApiError::new(
                        StatusCode::FORBIDDEN,
                        "WORKSPACE_POLICY_FAIL_CLOSED",
                        msg,
                        false,
                    ))
                } else {
                    let outcome = WorkspacePolicyOutcome::Absent;
                    self.last_outcome = Some(outcome.clone());
                    Ok(outcome)
                }
            }
            Err((code, msg)) => {
                self.last_outcome = Some(WorkspacePolicyOutcome::FailedClosed {
                    code,
                    message: msg.clone(),
                });
                Err(ApiError::new(StatusCode::FORBIDDEN, code, msg, false))
            }
        }
    }
}

pub(crate) fn inspect_non_symlink_root(
    workspace_root: &Path,
) -> Result<PathBuf, (&'static str, String)> {
    let root_meta = fs::symlink_metadata(workspace_root).map_err(|err| {
        (
            "WORKSPACE_POLICY_FAIL_CLOSED",
            format!(
                "failed inspecting workspace root '{}': {err}",
                workspace_root.display()
            ),
        )
    })?;
    if is_reparse_or_symlink(&root_meta) || !root_meta.is_dir() {
        return Err((
            "WORKSPACE_POLICY_SYMLINK_REJECTED",
            "workspace root must be a regular non-symlink directory".to_string(),
        ));
    }
    fs::canonicalize(workspace_root).map_err(|err| {
        (
            "WORKSPACE_POLICY_FAIL_CLOSED",
            format!("failed canonicalizing workspace root: {err}"),
        )
    })
}

pub(crate) fn read_bounded_regular_utf8(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<String, (&'static str, String)> {
    let file = File::open(path).map_err(|e| {
        (
            "WORKSPACE_POLICY_FAIL_CLOSED",
            format!("failed opening {label}: {e}"),
        )
    })?;
    let meta = file.metadata().map_err(|e| {
        (
            "WORKSPACE_POLICY_FAIL_CLOSED",
            format!("failed inspecting {label}: {e}"),
        )
    })?;
    if is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err((
            "WORKSPACE_POLICY_SYMLINK_REJECTED",
            format!("{label} handle must be a regular non-symlink file"),
        ));
    }
    if meta.len() > max_bytes as u64 {
        return Err((
            "WORKSPACE_POLICY_FAIL_CLOSED",
            format!("{label} exceeds {max_bytes} byte limit"),
        ));
    }
    let mut buf = Vec::new();
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| {
            (
                "WORKSPACE_POLICY_FAIL_CLOSED",
                format!("failed reading {label}: {e}"),
            )
        })?;
    if buf.len() > max_bytes {
        return Err((
            "WORKSPACE_POLICY_FAIL_CLOSED",
            format!("{label} exceeds {max_bytes} byte limit"),
        ));
    }
    String::from_utf8(buf).map_err(|_| {
        (
            "WORKSPACE_POLICY_FAIL_CLOSED",
            format!("{label} must be valid UTF-8"),
        )
    })
}

fn read_workspace_policy_bounded(
    workspace_root: &Path,
) -> Result<Option<String>, (&'static str, String)> {
    let canon_root = inspect_non_symlink_root(workspace_root)?;

    let mut cursor = canon_root.clone();
    let parts: Vec<&str> = WORKSPACE_POLICY_REL_PATH
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let Some((file_part, dir_parts)) = parts.split_last() else {
        return Ok(None);
    };

    for dir_seg in dir_parts {
        cursor.push(dir_seg);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) if is_reparse_or_symlink(&meta) || !meta.is_dir() => {
                return Err((
                    "WORKSPACE_POLICY_SYMLINK_REJECTED",
                    format!("workspace policy directory '{WORKSPACE_POLICY_REL_PATH}' must not be a symlink/reparse point"),
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err((
                    "WORKSPACE_POLICY_FAIL_CLOSED",
                    format!("failed inspecting policy directory: {err}"),
                ))
            }
        }
    }

    cursor.push(file_part);
    match fs::symlink_metadata(&cursor) {
        Ok(meta) if is_reparse_or_symlink(&meta) || !meta.is_file() => {
            return Err((
                "WORKSPACE_POLICY_SYMLINK_REJECTED",
                format!("'{WORKSPACE_POLICY_REL_PATH}' must be a regular non-symlink file"),
            ));
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err((
                "WORKSPACE_POLICY_FAIL_CLOSED",
                format!("failed inspecting policy file: {err}"),
            ))
        }
    }

    let canon_file = fs::canonicalize(&cursor).map_err(|e| {
        (
            "WORKSPACE_POLICY_FAIL_CLOSED",
            format!("failed resolving policy path: {e}"),
        )
    })?;
    if !canon_file.starts_with(&canon_root) {
        return Err((
            "WORKSPACE_POLICY_SYMLINK_REJECTED",
            "workspace policy path escapes workspace root allowlist".to_string(),
        ));
    }
    read_bounded_regular_utf8(&canon_file, MAX_WORKSPACE_POLICY_BYTES, "workspace policy").map(Some)
}

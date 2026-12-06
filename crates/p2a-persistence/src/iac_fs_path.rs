//! Path-validation helpers for workspace-bounded IaC file access (`WL-5` / 5C).

use std::path::{Component, Path, PathBuf};

use p2a_ports::{PortError, MAX_IAC_DIR_DEPTH};

pub(crate) fn is_allowlisted_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "tf" | "tfvars" | "json" | "yaml" | "yml"
    )
}

pub(crate) fn validate_iac_rel_path(rel_path: &str) -> Result<(PathBuf, String), PortError> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        return Err(PortError::policy_denied(
            "IaC relative path must be non-empty and free of control characters",
        ));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') || trimmed.contains('\\') {
        return Err(PortError::policy_denied(
            "absolute, UNC, or backslash paths are forbidden; use clean forward-slash relative paths",
        ));
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err(PortError::policy_denied(
            "absolute paths are forbidden; supply a workspace-relative path",
        ));
    }

    let mut clean = PathBuf::new();
    let mut depth = 0usize;
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let Some(seg_str) = seg.to_str() else {
                    return Err(PortError::policy_denied("non-UTF-8 path segment rejected"));
                };
                if seg_str.starts_with('.') || seg_str.contains(':') {
                    return Err(PortError::policy_denied(format!(
                        "hidden or prefixed path segment '{seg_str}' is forbidden"
                    )));
                }
                depth += 1;
                if depth > MAX_IAC_DIR_DEPTH {
                    return Err(PortError::policy_denied(format!(
                        "path depth exceeds maximum allowed ({MAX_IAC_DIR_DEPTH})"
                    )));
                }
                clean.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PortError::policy_denied(format!(
                    "path traversal rejected in '{trimmed}'"
                )));
            }
        }
    }
    if depth == 0 {
        return Err(PortError::policy_denied(
            "IaC path must identify a file within the workspace",
        ));
    }
    let ext = clean
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !is_allowlisted_ext(&ext) {
        return Err(PortError::invalid_input(format!(
            "unsupported IaC file extension '.{ext}'; allowed: .tf, .tfvars, .json, .yaml, .yml"
        )));
    }
    Ok((clean, ext))
}

pub(crate) fn format_rel_forward(rel: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for c in rel.components() {
        let Component::Normal(seg) = c else {
            return None;
        };
        parts.push(seg.to_str()?.to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

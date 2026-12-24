use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

static SANDBOX_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn validate_executable_allowlist(path: &Path) -> Result<(), PortError> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let allowed = matches!(
        file_name.as_str(),
        "terraform" | "terraform.exe" | "tofu" | "tofu.exe"
    );
    if !allowed {
        return Err(PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            format!(
                "IaC CLI validator binary '{file_name}' is not in the allowlist (terraform/tofu)"
            ),
            false,
        ));
    }
    Ok(())
}

pub(super) fn validate_staged_filenames(files: &BTreeMap<String, String>) -> Result<(), PortError> {
    for name in files.keys() {
        if name.is_empty()
            || name.contains("..")
            || name.contains('/')
            || name.contains('\\')
            || !name.ends_with(".tf")
        {
            return Err(PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                format!("disallowed staged HCL filename '{name}'"),
                false,
            ));
        }
    }
    Ok(())
}

/// Validates and canonicalizes an optional read-only Terraform plugin mirror directory.
/// Rejects empty strings, control characters, `..` traversal components, symlinks/reparse points,
/// missing paths, and non-directory paths.
pub(super) fn validate_and_canonicalize_plugin_dir(raw: &str) -> Result<PathBuf, PortError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            "plugin_dir must be a non-empty valid directory path without control characters",
            false,
        ));
    }
    let path = Path::new(trimmed);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            "plugin_dir must not contain '..' path traversal components",
            false,
        ));
    }
    let meta = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            PortError::new(
                port_error_codes::NOT_FOUND,
                PortErrorCategory::NotFound,
                format!("plugin_dir does not exist: '{}'", path.display()),
                false,
            )
        } else {
            PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                format!("cannot inspect plugin_dir '{}': {e}", path.display()),
                false,
            )
        }
    })?;
    if meta.file_type().is_symlink() || is_windows_reparse_point(&meta) {
        return Err(PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            "plugin_dir must not be a symlink or reparse point",
            false,
        ));
    }
    if !meta.is_dir() {
        return Err(PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            format!("plugin_dir is not a directory: '{}'", path.display()),
            false,
        ));
    }
    fs::canonicalize(path).map_err(|e| {
        PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            format!("failed canonicalizing plugin_dir '{}': {e}", path.display()),
            false,
        )
    })
}

#[cfg(windows)]
fn is_windows_reparse_point(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_windows_reparse_point(_meta: &fs::Metadata) -> bool {
    false
}

pub(super) struct SandboxWorkspace {
    dir: PathBuf,
}

impl SandboxWorkspace {
    pub(super) fn create_and_stage(files: &BTreeMap<String, String>) -> Result<Self, PortError> {
        let seq = SANDBOX_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "p2a_iac_validate_sandbox_{}_{}_{}",
            std::process::id(),
            seq,
            files.len()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed creating sandbox temp workspace: {e}"),
                false,
            )
        })?;
        for (name, content) in files {
            if let Err(e) = fs::write(dir.join(name), content.as_bytes()) {
                let _ = fs::remove_dir_all(&dir);
                return Err(PortError::new(
                    port_error_codes::INTERNAL,
                    PortErrorCategory::Internal,
                    format!("failed staging HCL file '{name}': {e}"),
                    false,
                ));
            }
        }
        Ok(Self { dir })
    }

    pub(super) fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for SandboxWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

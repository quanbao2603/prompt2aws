//! Atomic, symlink-safe JSON store for `.prompt2aws/server-runtime.json` implementing
//! `p2a_ports::WorkspaceRuntimeDescriptorPort` (`ADR-020`, `ADR-023`).

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_ports::{
    port_error_codes, EntropySourcePort, PortError, PortErrorCategory, WorkspaceRuntimeDescriptor,
    WorkspaceRuntimeDescriptorPort,
};
use p2a_security::{OsEntropySource, Redactor};

use crate::workspace_fs_guard::{
    inspect_non_symlink_root, io_port_err, read_bounded_regular_utf8,
    walk_create_parent_no_symlink, walk_existing_file_no_symlink, write_file_bytes_atomic,
    WalkOutcome,
};

pub const RUNTIME_DESCRIPTOR_SCHEMA_VERSION: u32 = 1;
pub const RUNTIME_DESCRIPTOR_REL_PATH: &str = ".prompt2aws/server-runtime.json";
pub const MAX_RUNTIME_DESCRIPTOR_BYTES: usize = 16 * 1024;
const MAX_INSTANCE_ID_CHARS: usize = 128;

/// Atomic, symlink-safe store for `.prompt2aws/server-runtime.json` with compare-before-delete ownership.
#[derive(Clone)]
pub struct WorkspaceRuntimeDescriptorStore {
    root: PathBuf,
    entropy: Arc<dyn EntropySourcePort>,
}

impl std::fmt::Debug for WorkspaceRuntimeDescriptorStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceRuntimeDescriptorStore")
            .field("root", &self.root)
            .finish()
    }
}

impl WorkspaceRuntimeDescriptorStore {
    pub fn new(root: impl Into<PathBuf>, entropy: Arc<dyn EntropySourcePort>) -> Self {
        Self {
            root: root.into(),
            entropy,
        }
    }

    pub fn with_os_entropy(root: impl Into<PathBuf>) -> Self {
        Self::new(root, Arc::new(OsEntropySource))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

fn descriptor_segments() -> Vec<String> {
    vec![".prompt2aws".to_string(), "server-runtime.json".to_string()]
}

impl WorkspaceRuntimeDescriptorPort for WorkspaceRuntimeDescriptorStore {
    fn write_descriptor(&self, descriptor: &WorkspaceRuntimeDescriptor) -> Result<(), PortError> {
        validate_runtime_descriptor(descriptor)?;
        let pretty = serde_json::to_string_pretty(descriptor).map_err(|err| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed serializing runtime descriptor: {err}"),
                false,
            )
        })?;
        if pretty.len() > MAX_RUNTIME_DESCRIPTOR_BYTES {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!(
                    "serialized runtime descriptor exceeds {MAX_RUNTIME_DESCRIPTOR_BYTES} byte limit"
                ),
                false,
            ));
        }
        let lower = pretty.to_ascii_lowercase();
        if lower.contains("session_token") || lower.contains("mcp_http_token") {
            return Err(PortError::policy_denied(
                "runtime descriptor serialization guard rejected token field",
            ));
        }

        let Some(canon_root) = inspect_non_symlink_root(&self.root)? else {
            return Err(PortError::not_found(format!(
                "workspace root '{}' does not exist",
                self.root.display()
            )));
        };
        let parent_dir = walk_create_parent_no_symlink(
            &canon_root,
            &[".prompt2aws".to_string()],
            RUNTIME_DESCRIPTOR_REL_PATH,
        )?;
        let target = parent_dir.join("server-runtime.json");
        write_file_bytes_atomic(&target, pretty.as_bytes(), self.entropy.as_ref())
    }

    fn read_descriptor(&self) -> Result<Option<WorkspaceRuntimeDescriptor>, PortError> {
        let Some(canon_root) = inspect_non_symlink_root(&self.root)? else {
            return Ok(None);
        };
        let segs = descriptor_segments();
        match walk_existing_file_no_symlink(&canon_root, &segs, RUNTIME_DESCRIPTOR_REL_PATH)? {
            WalkOutcome::Missing => Ok(None),
            WalkOutcome::NotRegularFile => Err(PortError::policy_denied(
                "runtime descriptor must be a regular non-symlink file",
            )),
            WalkOutcome::RegularFile(canon_file) => {
                let raw = read_bounded_regular_utf8(
                    &canon_file,
                    MAX_RUNTIME_DESCRIPTOR_BYTES,
                    RUNTIME_DESCRIPTOR_REL_PATH,
                )?;
                let trimmed = raw.trim();
                if trimmed.is_empty() || raw.contains('\0') {
                    return Err(PortError::invalid_input(
                        "runtime descriptor must be non-empty UTF-8 JSON without NUL bytes",
                    ));
                }
                let parsed: WorkspaceRuntimeDescriptor =
                    serde_json::from_str(trimmed).map_err(|err| {
                        PortError::invalid_input(format!(
                            "failed parsing runtime descriptor JSON: {err}"
                        ))
                    })?;
                validate_runtime_descriptor(&parsed)?;
                Ok(Some(parsed))
            }
        }
    }

    fn cleanup_descriptor(&self, expected_instance_id: &str) -> Result<(), PortError> {
        let Some(canon_root) = inspect_non_symlink_root(&self.root)? else {
            return Ok(());
        };
        let segs = descriptor_segments();
        let canon_target =
            match walk_existing_file_no_symlink(&canon_root, &segs, RUNTIME_DESCRIPTOR_REL_PATH)? {
                WalkOutcome::Missing => return Ok(()),
                WalkOutcome::NotRegularFile => {
                    return Err(PortError::policy_denied(
                        "runtime descriptor must be a regular non-symlink file",
                    ))
                }
                WalkOutcome::RegularFile(p) => p,
            };

        let raw = match read_bounded_regular_utf8(
            &canon_target,
            MAX_RUNTIME_DESCRIPTOR_BYTES,
            RUNTIME_DESCRIPTOR_REL_PATH,
        ) {
            Ok(text) => text,
            Err(_) => return Ok(()),
        };
        let Ok(current) = serde_json::from_str::<WorkspaceRuntimeDescriptor>(raw.trim()) else {
            return Ok(());
        };
        if validate_runtime_descriptor(&current).is_err() {
            return Ok(());
        }
        if current.instance_id != expected_instance_id {
            return Ok(());
        }
        match fs::remove_file(&canon_target) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_port_err(format!(
                "failed removing runtime descriptor: {err}"
            ))),
        }
    }
}

fn validate_runtime_descriptor(desc: &WorkspaceRuntimeDescriptor) -> Result<(), PortError> {
    if desc.schema_version != RUNTIME_DESCRIPTOR_SCHEMA_VERSION {
        return Err(PortError::new(
            "UNSUPPORTED_RUNTIME_DESCRIPTOR_VERSION",
            PortErrorCategory::InvalidInput,
            format!(
                "unsupported runtime descriptor schema_version {}; expected {RUNTIME_DESCRIPTOR_SCHEMA_VERSION}",
                desc.schema_version
            ),
            false,
        ));
    }
    if desc.workspace_id.len() != 64
        || !desc
            .workspace_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(PortError::invalid_input(
            "workspace_id must be a 64-character lowercase SHA-256 hex digest",
        ));
    }
    if desc.pid == 0 {
        return Err(PortError::invalid_input("pid must be greater than 0"));
    }
    validate_instance_id(&desc.instance_id)?;
    let formatted_host = match desc.host.as_str() {
        "127.0.0.1" => "127.0.0.1",
        "::1" | "[::1]" => "[::1]",
        other => {
            return Err(PortError::new(
                "RUNTIME_DESCRIPTOR_HOST_REJECTED",
                PortErrorCategory::PolicyDenied,
                format!(
                    "runtime descriptor host '{other}' is forbidden; only loopback IP addresses (127.0.0.1 or ::1) are allowed"
                ),
                false,
            ));
        }
    };
    if desc.port == 0 {
        return Err(PortError::invalid_input(
            "port must be in 1..=65535 (non-zero)",
        ));
    }
    let expected_base = format!("http://{formatted_host}:{}", desc.port);
    let expected_with_slash = format!("{expected_base}/");
    if desc.web_url != expected_base && desc.web_url != expected_with_slash {
        return Err(PortError::invalid_input(format!(
            "web_url '{}' does not match canonical loopback base '{expected_base}'",
            desc.web_url
        )));
    }
    Ok(())
}

fn validate_instance_id(instance_id: &str) -> Result<(), PortError> {
    let trimmed = instance_id.trim();
    if trimmed.is_empty()
        || trimmed != instance_id
        || trimmed.chars().count() > MAX_INSTANCE_ID_CHARS
        || trimmed.chars().any(char::is_control)
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(PortError::invalid_input(
            "instance_id must be non-empty, <= 128 non-whitespace chars without control characters",
        ));
    }
    if Redactor::new().redact_text(trimmed).1.redacted_count > 0 {
        return Err(PortError::invalid_input(
            "instance_id failed secret redaction guard",
        ));
    }
    Ok(())
}

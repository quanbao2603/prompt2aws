//! Runtime descriptor identity and loopback construction helpers for `prompt2aws-server` (`ADR-020`, `C3-1`, `M3-3`).
//!
//! Security invariants:
//! - Loopback IP literals ONLY (`127.0.0.1` or `::1`), non-zero port.
//! - NEVER persists `session_token`, `mcp_http_token`, or raw secrets.
//! - Atomic persistence, bounded read verification, and compare-before-delete ownership live in
//!   `p2a_application::RuntimeHandoffService` (`WorkspaceRuntimeDescriptorPort`).

use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};

use p2a_application::{compute_workspace_id_hash, AuthModelFacade, LoopbackRuntimeDescriptor};

/// Generates a unique, non-secret `instance_id` suitable for `LoopbackRuntimeDescriptor`.
pub fn generate_instance_id(pid: u32, auth: &AuthModelFacade<'_>) -> Result<String, String> {
    let nonce = auth.random_nonce_hex().map_err(|err| err.to_string())?;
    Ok(format!("srv_{pid}_{nonce}"))
}

#[cfg(windows)]
fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// Builds and validates a `LoopbackRuntimeDescriptor` for a bound loopback socket and workspace root.
pub fn build_runtime_descriptor(
    workspace_root: &Path,
    bound_addr: SocketAddr,
    mcp_http_enabled: bool,
    instance_id: &str,
    started_at_epoch_secs: u64,
) -> Result<LoopbackRuntimeDescriptor, String> {
    let host = match bound_addr.ip() {
        IpAddr::V4(v4) if v4 == Ipv4Addr::LOCALHOST => "127.0.0.1".to_string(),
        IpAddr::V6(v6) if v6 == Ipv6Addr::LOCALHOST => "::1".to_string(),
        other => other.to_string(),
    };
    let canon_root = canonicalize_non_symlink_dir(workspace_root)?;
    let workspace_id = compute_workspace_id_hash(&canon_root.to_string_lossy());
    let desc = LoopbackRuntimeDescriptor::new(
        workspace_id,
        std::process::id(),
        instance_id.to_string(),
        host,
        bound_addr.port(),
        mcp_http_enabled,
        started_at_epoch_secs,
    )
    .map_err(|err| err.to_string())?;
    desc.validate().map_err(|err| err.to_string())?;
    Ok(desc)
}

fn canonicalize_non_symlink_dir(dir: &Path) -> Result<PathBuf, String> {
    let meta = fs::symlink_metadata(dir).map_err(|err| {
        format!(
            "failed inspecting workspace root '{}': {err}",
            dir.display()
        )
    })?;
    if is_reparse_or_symlink(&meta) || !meta.is_dir() {
        return Err("workspace root must be a regular non-symlink directory".to_string());
    }
    fs::canonicalize(dir).map_err(|err| {
        format!(
            "failed canonicalizing workspace root '{}': {err}",
            dir.display()
        )
    })
}

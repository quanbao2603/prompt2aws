//! Atomic persistence and compare-before-delete ownership management for
//! `.prompt2aws/server-runtime.json` (`ADR-020`, `C3-1`, `M3-3`).
//!
//! Lives outside `src/routes/` (`Gate 4`) and never imports `p2a_infrastructure` (`Gate 2`).
//! Security invariants:
//! - Loopback IP literals ONLY (`127.0.0.1` or `::1`), non-zero port.
//! - NEVER persists `session_token`, `mcp_http_token`, or raw secrets.
//! - Rejects symlinks and NTFS reparse points before reading or deleting.
//! - On shutdown, compares `(instance_id, pid, workspace_id)` before removing so a
//!   newer server instance's descriptor is never deleted.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};

use p2a_application::{
    compute_workspace_id_hash, LoopbackRuntimeDescriptor, MAX_RUNTIME_DESCRIPTOR_BYTES,
    RUNTIME_DESCRIPTOR_REL_PATH,
};

use crate::middleware::generate_random_nonce;

/// Generates a unique, non-secret `instance_id` suitable for `LoopbackRuntimeDescriptor`.
pub fn generate_instance_id(pid: u32) -> Result<String, String> {
    let nonce = generate_random_nonce()?;
    Ok(format!("srv_{pid}_{nonce}"))
}

/// Checks if metadata refers to a symlink or Windows NTFS reparse point / junction.
pub(crate) fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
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

/// Validates and atomically writes `desc` to `.prompt2aws/server-runtime.json` using the
/// injected `WorkspaceProjectStore::write_bytes_atomic`-compatible writer.
pub fn persist_runtime_descriptor_with<F>(
    desc: &LoopbackRuntimeDescriptor,
    write_atomic: F,
) -> Result<PathBuf, String>
where
    F: FnOnce(&Path, &[u8]) -> Result<PathBuf, String>,
{
    let pretty = desc.to_pretty_json().map_err(|err| err.to_string())?;
    if pretty.len() > MAX_RUNTIME_DESCRIPTOR_BYTES {
        return Err("serialized runtime descriptor exceeds 16 KiB limit".to_string());
    }
    let lower = pretty.to_ascii_lowercase();
    if lower.contains("session_token") || lower.contains("mcp_http_token") {
        return Err("runtime descriptor serialization guard rejected token field".to_string());
    }
    write_atomic(Path::new(RUNTIME_DESCRIPTOR_REL_PATH), pretty.as_bytes())
}

/// Safely reads and validates `.prompt2aws/server-runtime.json` without following symlinks/reparse points.
pub fn read_runtime_descriptor_bounded(
    workspace_root: &Path,
) -> Result<Option<LoopbackRuntimeDescriptor>, String> {
    let Some(path) = resolve_existing_descriptor_path(workspace_root)? else {
        return Ok(None);
    };
    let file =
        File::open(&path).map_err(|err| format!("failed opening runtime descriptor: {err}"))?;
    let meta = file
        .metadata()
        .map_err(|err| format!("failed inspecting runtime descriptor handle: {err}"))?;
    if is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err("runtime descriptor handle must be a regular non-symlink file".to_string());
    }
    if meta.len() > MAX_RUNTIME_DESCRIPTOR_BYTES as u64 {
        return Err("runtime descriptor exceeds 16 KiB limit".to_string());
    }
    let mut buf = Vec::new();
    file.take((MAX_RUNTIME_DESCRIPTOR_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| format!("failed reading runtime descriptor: {err}"))?;
    if buf.len() > MAX_RUNTIME_DESCRIPTOR_BYTES {
        return Err("runtime descriptor exceeds 16 KiB limit".to_string());
    }
    let raw =
        String::from_utf8(buf).map_err(|_| "runtime descriptor is not valid UTF-8".to_string())?;
    let parsed = LoopbackRuntimeDescriptor::parse_json(&raw).map_err(|err| err.to_string())?;
    Ok(Some(parsed))
}

/// Removes `.prompt2aws/server-runtime.json` ONLY if it currently belongs to `expected`
/// (`instance_id`, `pid`, and `workspace_id` all match). Returns `Ok(true)` if removed,
/// `Ok(false)` if absent or owned by a different/newer instance.
pub fn remove_runtime_descriptor_if_owner(
    workspace_root: &Path,
    expected: &LoopbackRuntimeDescriptor,
) -> Result<bool, String> {
    let Some(path) = resolve_existing_descriptor_path(workspace_root)? else {
        return Ok(false);
    };
    let current = match read_runtime_descriptor_bounded(workspace_root) {
        Ok(Some(desc)) => desc,
        Ok(None) => return Ok(false),
        Err(_) => return Ok(false),
    };
    if current.instance_id != expected.instance_id
        || current.pid != expected.pid
        || current.workspace_id != expected.workspace_id
    {
        return Ok(false);
    }
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("failed removing runtime descriptor: {err}")),
    }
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

fn resolve_existing_descriptor_path(workspace_root: &Path) -> Result<Option<PathBuf>, String> {
    let canon_root = match fs::symlink_metadata(workspace_root) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) || !meta.is_dir() {
                return Err("workspace root must be a regular non-symlink directory".to_string());
            }
            fs::canonicalize(workspace_root)
                .map_err(|err| format!("failed canonicalizing workspace root: {err}"))?
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("failed inspecting workspace root: {err}")),
    };

    let mut cursor = canon_root.clone();
    for seg in [".prompt2aws", "server-runtime.json"] {
        cursor.push(seg);
        let meta = match fs::symlink_metadata(&cursor) {
            Ok(m) => m,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("failed inspecting '{seg}': {err}")),
        };
        if is_reparse_or_symlink(&meta) {
            return Err(format!("symlink/reparse point rejected at '{seg}'"));
        }
        if seg == ".prompt2aws" && !meta.is_dir() {
            return Err(".prompt2aws is not a directory".to_string());
        }
        if seg == "server-runtime.json" && !meta.is_file() {
            return Err("server-runtime.json is not a regular file".to_string());
        }
    }
    let canon_target = fs::canonicalize(&cursor)
        .map_err(|err| format!("failed resolving runtime descriptor path: {err}"))?;
    if !canon_target.starts_with(&canon_root) {
        return Err("runtime descriptor path escapes workspace root".to_string());
    }
    Ok(Some(canon_target))
}

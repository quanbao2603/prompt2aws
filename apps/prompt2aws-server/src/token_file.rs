//! Bounded, symlink-safe `mcp_http_token` loading and hex validation (`M-P0-3`, `W-P0-8`).

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use zeroize::Zeroize;

/// Maximum byte size allowed for `--mcp-http-token-file` (`M-P0-3`).
pub const MAX_MCP_TOKEN_FILE_BYTES: usize = 128;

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

/// Validates canonical 64-char lowercase hex representing a 32-byte secret (`M-P0-3`).
/// Rejects whitespace, control characters, uppercase hex, or non-hex bytes without leaking input.
pub fn validate_canonical_mcp_token(raw: &str) -> Result<String, String> {
    if raw.len() != 64 || !raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(
            "MCP HTTP token must be exactly 64 lowercase hexadecimal characters (32 bytes, no whitespace or control characters)"
                .to_string(),
        );
    }
    let mut decoded = hex::decode(raw).map_err(|_| {
        "MCP HTTP token must decode cleanly as 32 lowercase hexadecimal bytes".to_string()
    })?;
    let len_ok = decoded.len() == 32;
    decoded.zeroize();
    if !len_ok {
        return Err("MCP HTTP token must decode to exactly 32 bytes".to_string());
    }
    Ok(raw.to_string())
}

/// Loads and validates `mcp_http_token` from an environment variable name (`M-P0-3`).
pub fn load_mcp_http_token_from_env(var_name: &str) -> Result<String, String> {
    let trimmed_var = var_name.trim();
    if trimmed_var.is_empty()
        || trimmed_var.contains('=')
        || trimmed_var.chars().any(char::is_control)
    {
        return Err("Invalid --mcp-http-token-env variable name".to_string());
    }
    let mut val = std::env::var(trimmed_var).map_err(|_| {
        format!("Environment variable '{trimmed_var}' for --mcp-http-token-env is unset or not valid UTF-8")
    })?;
    let res = validate_canonical_mcp_token(&val);
    val.zeroize();
    res
}

/// Loads and validates `mcp_http_token` from a bounded, non-symlink/reparse single-line file (`M-P0-3`).
pub fn load_mcp_http_token_from_file(path: &Path) -> Result<String, String> {
    let path_str = path.to_string_lossy();
    if path_str.is_empty() || path_str.contains('\0') {
        return Err("Invalid --mcp-http-token-file path".to_string());
    }
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        if let Ok(meta) = fs::symlink_metadata(ancestor) {
            if is_reparse_or_symlink(&meta) {
                return Err(format!(
                    "MCP HTTP token file ancestor '{}' cannot be a symlink or reparse point",
                    ancestor.display()
                ));
            }
        }
    }
    let link_meta = fs::symlink_metadata(path).map_err(|err| {
        format!(
            "Failed to inspect MCP HTTP token file '{}': {err}",
            path.display()
        )
    })?;
    if is_reparse_or_symlink(&link_meta) || !link_meta.is_file() {
        return Err(format!(
            "MCP HTTP token file '{}' must be a regular non-symlink file",
            path.display()
        ));
    }
    if link_meta.len() > MAX_MCP_TOKEN_FILE_BYTES as u64 {
        return Err(format!(
            "MCP HTTP token file '{}' exceeds {} bytes",
            path.display(),
            MAX_MCP_TOKEN_FILE_BYTES
        ));
    }
    let file = File::open(path).map_err(|err| {
        format!(
            "Failed to open MCP HTTP token file '{}': {err}",
            path.display()
        )
    })?;
    let handle_meta = file.metadata().map_err(|err| {
        format!(
            "Failed to read metadata for MCP HTTP token file '{}': {err}",
            path.display()
        )
    })?;
    if is_reparse_or_symlink(&handle_meta) || !handle_meta.is_file() {
        return Err(format!(
            "MCP HTTP token file '{}' changed to non-regular or symlink file",
            path.display()
        ));
    }
    verify_token_file_permissions(path, &handle_meta)?;

    let mut raw_bytes = Vec::with_capacity(MAX_MCP_TOKEN_FILE_BYTES + 1);
    file.take((MAX_MCP_TOKEN_FILE_BYTES + 1) as u64)
        .read_to_end(&mut raw_bytes)
        .map_err(|err| {
            format!(
                "Failed to read MCP HTTP token file '{}': {err}",
                path.display()
            )
        })?;
    if raw_bytes.len() > MAX_MCP_TOKEN_FILE_BYTES {
        raw_bytes.zeroize();
        return Err(format!(
            "MCP HTTP token file '{}' exceeds {} bytes",
            path.display(),
            MAX_MCP_TOKEN_FILE_BYTES
        ));
    }
    let mut text = match String::from_utf8(raw_bytes) {
        Ok(s) => s,
        Err(err) => {
            let mut bytes = err.into_bytes();
            bytes.zeroize();
            return Err("MCP HTTP token file must be valid UTF-8".to_string());
        }
    };
    let line = strip_single_trailing_newline(&text);
    let res = validate_canonical_mcp_token(line);
    text.zeroize();
    res
}

fn strip_single_trailing_newline(s: &str) -> &str {
    if let Some(without_lf) = s.strip_suffix('\n') {
        without_lf.strip_suffix('\r').unwrap_or(without_lf)
    } else {
        s
    }
}

#[cfg(unix)]
fn verify_token_file_permissions(path: &Path, meta: &fs::Metadata) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode() & 0o777;
    if (mode & 0o077) != 0 {
        return Err(format!(
            "MCP HTTP token file '{}' permissions ({:03o}) are too permissive; require owner-only 0600",
            path.display(),
            mode
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn verify_token_file_permissions(_path: &Path, _meta: &fs::Metadata) -> Result<(), String> {
    // Windows: symlink/reparse & regular-file checks above run fail-closed without unsafe Win32 FFI
    // (Gate 3 forbids unsafe) or spawning icacls.exe (Gate 5 forbids Command::new outside iac_sandbox).
    Ok(())
}

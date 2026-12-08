//! Filesystem-backed workspace HMAC approval signing key persistence (`P0-1`, `P1-2`).
//!
//! Lives exclusively in outer `p2a-security` so `p2a-security-core` remains 100% free of
//! `std::fs` and OS APIs.

use std::fs;
use std::io::Write;
use std::path::Path;

use p2a_ports::{EntropySourcePort, PortError};
use p2a_security_core::{
    security_error_codes, ApprovalTokenGuard, SecretString, SecurityError,
    APPROVAL_SIGNING_KEY_BYTES,
};

/// OS CSPRNG adapter implementing [`EntropySourcePort`] (`ADR-016`).
///
/// Always hard-fails with `PORT_CSPRNG_UNAVAILABLE` if `getrandom::fill` fails — zero fallback.
#[derive(Debug, Clone, Copy, Default)]
pub struct OsEntropySource;

impl EntropySourcePort for OsEntropySource {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        getrandom::fill(dest).map_err(|err| {
            PortError::csprng_unavailable(format!("OS CSPRNG failed while filling bytes: {err}"))
        })
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        let mut buf = [0u8; 16];
        self.fill_bytes(&mut buf)?;
        Ok(buf)
    }
}

/// Generates an ephemeral 32-byte CSPRNG [`ApprovalTokenGuard`] using [`OsEntropySource`].
///
/// Hard-fails with `SECURITY_CSPRNG_UNAVAILABLE` if the OS CSPRNG is unavailable (`ADR-016`).
pub fn new_random_approval_guard() -> Result<ApprovalTokenGuard, SecurityError> {
    ApprovalTokenGuard::from_entropy(&OsEntropySource)
}

/// Loads an existing 32-byte CSPRNG workspace signing key from `path`, or atomically generates
/// and persists a fresh 32-byte key with owner-only permissions (`0o600` on Unix) so sibling
/// processes (Server <-> MCP) operating on the same workspace share one key across restarts (`P0-1`).
pub fn load_or_create_workspace_approval_guard(
    path: &Path,
) -> Result<ApprovalTokenGuard, SecurityError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(SecurityError::new(
                    security_error_codes::SECRET_STORE_FAILED,
                    format!(
                        "refusing to load approval signing key from symlink '{}'",
                        path.display()
                    ),
                ));
            }
            return load_workspace_key_bytes(path).map(ApprovalTokenGuard::new);
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(SecurityError::new(
                security_error_codes::SECRET_STORE_FAILED,
                format!(
                    "failed inspecting approval signing key '{}': {err}",
                    path.display()
                ),
            ));
        }
    }

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| {
                SecurityError::new(
                    security_error_codes::SECRET_STORE_FAILED,
                    format!(
                        "failed creating directory '{}' for approval signing key: {err}",
                        parent.display()
                    ),
                )
            })?;
        }
    }

    let mut key_bytes = [0u8; APPROVAL_SIGNING_KEY_BYTES];
    getrandom::fill(&mut key_bytes).map_err(|err| {
        SecurityError::new(
            security_error_codes::CSPRNG_UNAVAILABLE,
            format!("OS CSPRNG failed while generating workspace approval signing key: {err}"),
        )
    })?;
    let mut suffix_bytes = [0u8; 8];
    getrandom::fill(&mut suffix_bytes).map_err(|err| {
        SecurityError::new(
            security_error_codes::CSPRNG_UNAVAILABLE,
            format!("OS CSPRNG failed while generating temporary key filename: {err}"),
        )
    })?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(".approval_hmac_key");
    let tmp_name = format!("{file_name}.tmp.{}", hex::encode(suffix_bytes));
    let tmp_path = path.with_file_name(tmp_name);

    let write_result = write_owner_only_key_file(&tmp_path, &key_bytes);
    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    // Atomically install without clobbering a key created concurrently by a sibling process.
    match fs::hard_link(&tmp_path, path) {
        Ok(()) => {
            let _ = fs::remove_file(&tmp_path);
            Ok(ApprovalTokenGuard::new(SecretString::new(hex::encode(
                key_bytes,
            ))))
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&tmp_path);
            load_workspace_key_bytes(path).map(ApprovalTokenGuard::new)
        }
        Err(_) => {
            // Fallback for filesystems without hard-link support.
            match fs::rename(&tmp_path, path) {
                Ok(()) => Ok(ApprovalTokenGuard::new(SecretString::new(hex::encode(
                    key_bytes,
                )))),
                Err(rename_err) => {
                    let _ = fs::remove_file(&tmp_path);
                    if path.exists() {
                        load_workspace_key_bytes(path).map(ApprovalTokenGuard::new)
                    } else {
                        Err(SecurityError::new(
                            security_error_codes::SECRET_STORE_FAILED,
                            format!(
                                "failed installing workspace approval signing key '{}': {rename_err}",
                                path.display()
                            ),
                        ))
                    }
                }
            }
        }
    }
}

fn load_workspace_key_bytes(path: &Path) -> Result<SecretString, SecurityError> {
    let meta = fs::symlink_metadata(path).map_err(|err| {
        SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!(
                "failed inspecting approval signing key '{}': {err}",
                path.display()
            ),
        )
    })?;
    if meta.file_type().is_symlink() {
        return Err(SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!(
                "refusing to load approval signing key from symlink '{}'",
                path.display()
            ),
        ));
    }
    let bytes = fs::read(path).map_err(|err| {
        SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!(
                "failed reading approval signing key '{}': {err}",
                path.display()
            ),
        )
    })?;
    if bytes.len() != APPROVAL_SIGNING_KEY_BYTES {
        return Err(SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!(
                "invalid approval signing key '{}' length: expected {APPROVAL_SIGNING_KEY_BYTES} bytes, got {}",
                path.display(),
                bytes.len()
            ),
        ));
    }
    if bytes.iter().all(|&b| b == 0) {
        return Err(SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!("invalid all-zero approval signing key '{}'", path.display()),
        ));
    }
    Ok(SecretString::new(hex::encode(bytes)))
}

fn write_owner_only_key_file(
    tmp_path: &Path,
    key_bytes: &[u8; APPROVAL_SIGNING_KEY_BYTES],
) -> Result<(), SecurityError> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(tmp_path).map_err(|err| {
        SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!(
                "failed creating temporary approval signing key '{}': {err}",
                tmp_path.display()
            ),
        )
    })?;
    file.write_all(key_bytes).map_err(|err| {
        SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!(
                "failed writing temporary approval signing key '{}': {err}",
                tmp_path.display()
            ),
        )
    })?;
    file.sync_all().map_err(|err| {
        SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!(
                "failed syncing temporary approval signing key '{}': {err}",
                tmp_path.display()
            ),
        )
    })?;
    Ok(())
}

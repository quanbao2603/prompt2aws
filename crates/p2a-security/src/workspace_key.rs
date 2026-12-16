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
use zeroize::Zeroizing;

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
    new_random_approval_guard_with_entropy(&OsEntropySource)
}

/// Generates an ephemeral 32-byte [`ApprovalTokenGuard`] using an injected [`EntropySourcePort`].
pub fn new_random_approval_guard_with_entropy(
    entropy: &dyn EntropySourcePort,
) -> Result<ApprovalTokenGuard, SecurityError> {
    ApprovalTokenGuard::from_entropy(entropy)
}

/// Loads an existing 32-byte CSPRNG workspace signing key from `path`, or atomically generates
/// and persists a fresh 32-byte key with owner-only permissions (`0o600` on Unix) using
/// [`OsEntropySource`] so sibling processes (Server <-> MCP) share one key across restarts (`P0-1`).
pub fn load_or_create_workspace_approval_guard(
    path: &Path,
) -> Result<ApprovalTokenGuard, SecurityError> {
    load_or_create_workspace_approval_guard_with_entropy(path, &OsEntropySource)
}

/// Loads an existing 32-byte workspace signing key from `path`, or atomically generates and
/// persists a fresh 32-byte key using the injected [`EntropySourcePort`] (`ADR-016`, DIP).
pub fn load_or_create_workspace_approval_guard_with_entropy(
    path: &Path,
    entropy: &dyn EntropySourcePort,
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

    let mut key_bytes = Zeroizing::new([0u8; APPROVAL_SIGNING_KEY_BYTES]);
    entropy.fill_bytes(&mut *key_bytes).map_err(|err| {
        SecurityError::new(
            security_error_codes::CSPRNG_UNAVAILABLE,
            format!("entropy source failed while generating workspace approval signing key: {err}"),
        )
    })?;
    if key_bytes.iter().all(|&b| b == 0) {
        return Err(SecurityError::new(
            security_error_codes::CSPRNG_UNAVAILABLE,
            "entropy source returned all-zero workspace approval signing key",
        ));
    }
    let mut suffix_bytes = [0u8; 8];
    entropy.fill_bytes(&mut suffix_bytes).map_err(|err| {
        SecurityError::new(
            security_error_codes::CSPRNG_UNAVAILABLE,
            format!("entropy source failed while generating temporary key filename: {err}"),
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
            Ok(ApprovalTokenGuard::new(encode_key_secret(
                key_bytes.as_slice(),
            )))
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&tmp_path);
            load_workspace_key_bytes(path).map(ApprovalTokenGuard::new)
        }
        Err(_) => {
            // Fallback for filesystems without hard-link support.
            match fs::rename(&tmp_path, path) {
                Ok(()) => Ok(ApprovalTokenGuard::new(encode_key_secret(
                    key_bytes.as_slice(),
                ))),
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
    let bytes = Zeroizing::new(fs::read(path).map_err(|err| {
        SecurityError::new(
            security_error_codes::SECRET_STORE_FAILED,
            format!(
                "failed reading approval signing key '{}': {err}",
                path.display()
            ),
        )
    })?);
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
    Ok(encode_key_secret(bytes.as_slice()))
}

fn encode_key_secret(bytes: &[u8]) -> SecretString {
    let encoded = Zeroizing::new(hex::encode(bytes));
    SecretString::new(encoded.as_str())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    struct DeterministicEntropy(AtomicU8);

    impl EntropySourcePort for DeterministicEntropy {
        fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
            for slot in dest.iter_mut() {
                let next = self.0.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
                *slot = if next == 0 { 1 } else { next };
            }
            Ok(())
        }

        fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
            let mut out = [0u8; 16];
            self.fill_bytes(&mut out)?;
            Ok(out)
        }
    }

    struct FailingEntropy;

    impl EntropySourcePort for FailingEntropy {
        fn fill_bytes(&self, _dest: &mut [u8]) -> Result<(), PortError> {
            Err(PortError::csprng_unavailable("injected csprng failure"))
        }

        fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
            Err(PortError::csprng_unavailable("injected csprng failure"))
        }
    }

    #[test]
    fn workspace_key_uses_injected_entropy_and_hard_fails_when_csprng_unavailable() {
        let dir = std::env::temp_dir().join(format!(
            "p2a_ws_key_entropy_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let key_path = dir.join(".approval_hmac_key");

        let fail_err =
            load_or_create_workspace_approval_guard_with_entropy(&key_path, &FailingEntropy)
                .err()
                .unwrap_or_else(|| unreachable!());
        assert_eq!(fail_err.code, security_error_codes::CSPRNG_UNAVAILABLE);
        assert!(!key_path.exists());

        let deterministic = DeterministicEntropy(AtomicU8::new(0));
        let guard = load_or_create_workspace_approval_guard_with_entropy(&key_path, &deterministic)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let persisted = fs::read(&key_path).ok().unwrap_or_else(|| unreachable!());
        assert_eq!(persisted.len(), APPROVAL_SIGNING_KEY_BYTES);
        let expected: Vec<u8> = (1..=32u8).collect();
        assert_eq!(persisted, expected);

        let reloaded =
            load_or_create_workspace_approval_guard_with_entropy(&key_path, &FailingEntropy)
                .ok()
                .unwrap_or_else(|| unreachable!());
        let mut tok = p2a_ports::ApprovalToken {
            token_id: "tok_det".to_string(),
            proposal_id: "prop_det".to_string(),
            action: "commit_ai_proposal".to_string(),
            actor: p2a_ports::ApprovalActor::CliUser,
            document_id: "doc_det".to_string(),
            expected_revision: 1,
            topology_fingerprint: "sha256:fp".to_string(),
            expires_at_epoch_secs: 2_000,
            nonce: "nonce_det".to_string(),
            signature: None,
        };
        guard.sign(&mut tok);
        assert!(reloaded
            .verify_and_consume_request(&p2a_security_core::ApprovalVerificationRequest {
                token: &tok,
                proposal_id: "prop_det",
                action: "commit_ai_proposal",
                actor: &p2a_ports::ApprovalActor::CliUser,
                document_id: "doc_det",
                expected_revision: 1,
                topology_fingerprint: "sha256:fp",
                now_epoch_secs: 1_500,
            })
            .is_ok());

        let _ = fs::remove_dir_all(&dir);
    }
}

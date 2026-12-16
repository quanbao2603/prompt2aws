//! Zeroizing secret container and `SecretStore` port (`AGENTS.md` §7.3 & §15).

use std::fmt;

use zeroize::Zeroize;

use crate::error::PortError;

/// Secret wrapper that zeroizes memory on drop, never implements `Serialize`,
/// and always renders `[REDACTED]` in `Debug` and `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Explicit opt-in accessor for outbound adapters that need to build an auth header.
    pub fn expose_secret(&self) -> &str {
        self.0.as_str()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Logical key identifying a BYOK provider or integration credential.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SecretKey {
    pub service: String,
    pub account: String,
}

impl SecretKey {
    /// Constructs an arbitrary secret key (`service`, `account`).
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    /// Canonical key for a named provider API credential (`ADR-023`).
    pub fn provider_api_key(provider_id: &str) -> Self {
        let normalized: String = provider_id
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|ch| if ch == '-' { '_' } else { ch })
            .collect();
        Self::new("prompt2aws", format!("{normalized}_api_key"))
    }

    /// Canonical key for a session model profile secret (`ADR-017`).
    pub fn session_model_profile_api_key(profile_id: &str) -> Self {
        Self::new("prompt2aws", format!("p2a.ai.model.{profile_id}"))
    }
}

/// Read-only secret lookup contract (`EnvSecretStore`, `ScopedSingleKeySecretStore`).
pub trait SecretReader: Send + Sync {
    /// Retrieves a secret by key, returning `Ok(None)` when absent.
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError>;
}

/// Writable secret mutation contract (`InMemorySecretStore`, `KeyringSecretStore`).
pub trait SecretWriter: Send + Sync {
    /// Persists or updates a secret by key.
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError>;

    /// Deletes a secret by key (idempotent when absent).
    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError>;
}

/// Outbound port for reading and storing BYOK secrets safely (`SecretReader + SecretWriter`).
pub trait SecretStore: SecretReader + SecretWriter {}

impl<T: SecretReader + SecretWriter + ?Sized> SecretStore for T {}

impl<T: SecretReader + ?Sized> SecretReader for std::sync::Arc<T> {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        (**self).get_secret(key)
    }
}

impl<T: SecretWriter + ?Sized> SecretWriter for std::sync::Arc<T> {
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        (**self).set_secret(key, value)
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        (**self).delete_secret(key)
    }
}

/// Pure outbound port for cryptographically strong random bytes (`ADR-016`).
///
/// Outer adapters (e.g. `OsEntropySource` in `p2a-security`) delegate to the OS CSPRNG
/// and MUST return a typed `PortError` (`CSPRNG_UNAVAILABLE`) on failure — zero fallback.
pub trait EntropySourcePort: Send + Sync {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError>;
    fn random_nonce_128(&self) -> Result<[u8; 16], PortError>;
}

impl<T: EntropySourcePort + ?Sized> EntropySourcePort for std::sync::Arc<T> {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        (**self).fill_bytes(dest)
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        (**self).random_nonce_128()
    }
}

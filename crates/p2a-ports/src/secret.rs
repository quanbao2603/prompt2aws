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
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    pub fn openai_api_key() -> Self {
        Self::new("prompt2aws", "openai_api_key")
    }

    pub fn gemini_api_key() -> Self {
        Self::new("prompt2aws", "gemini_api_key")
    }

    pub fn ollama_api_key() -> Self {
        Self::new("prompt2aws", "ollama_api_key")
    }

    pub fn bedrock_api_key() -> Self {
        Self::new("prompt2aws", "bedrock_api_key")
    }

    pub fn openai_compatible_api_key() -> Self {
        Self::new("prompt2aws", "openai_compatible_api_key")
    }

    pub fn anthropic_compatible_api_key() -> Self {
        Self::new("prompt2aws", "anthropic_compatible_api_key")
    }

    pub fn session_model_profile_api_key(profile_id: &str) -> Self {
        Self::new("prompt2aws", format!("p2a.ai.model.{profile_id}"))
    }
}

/// Outbound port for reading and storing BYOK secrets safely.
pub trait SecretStore: Send + Sync {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError>;
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError>;
    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError>;
}

impl<T: SecretStore + ?Sized> SecretStore for std::sync::Arc<T> {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        (**self).get_secret(key)
    }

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

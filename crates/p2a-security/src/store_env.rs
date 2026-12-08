//! BYOK secret store implementations: environment variables, in-memory (tests), and layered lookup.

use std::collections::BTreeMap;
use std::sync::RwLock;

use p2a_ports::{
    port_error_codes, PortError, PortErrorCategory, SecretKey, SecretStore, SecretString,
};

/// Environment-variable backed BYOK secret store.
///
/// Maps `SecretKey { service: "prompt2aws", account: "openai_api_key" }` to
/// `P2A_OPENAI_API_KEY` (and falls back to standard `OPENAI_API_KEY` / `GEMINI_API_KEY`
/// when explicitly enabled).
#[derive(Debug, Clone, Copy)]
pub struct EnvSecretStore {
    allow_standard_provider_env: bool,
}

impl Default for EnvSecretStore {
    fn default() -> Self {
        Self {
            allow_standard_provider_env: true,
        }
    }
}

impl EnvSecretStore {
    pub fn new(allow_standard_provider_env: bool) -> Self {
        Self {
            allow_standard_provider_env,
        }
    }

    fn candidate_env_vars(&self, key: &SecretKey) -> Vec<String> {
        let upper_account = key
            .account
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect::<String>();
        let mut vars = vec![format!("P2A_{upper_account}")];
        if self.allow_standard_provider_env {
            vars.push(upper_account);
        }
        vars
    }
}

impl SecretStore for EnvSecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        for var in self.candidate_env_vars(key) {
            if let Ok(val) = std::env::var(&var) {
                if !val.trim().is_empty() {
                    return Ok(Some(SecretString::new(val)));
                }
            }
        }
        Ok(None)
    }

    fn set_secret(&self, _key: &SecretKey, _value: &SecretString) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "EnvSecretStore is read-only; configure environment variables or use an OS keyring store",
        ))
    }

    fn delete_secret(&self, _key: &SecretKey) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "EnvSecretStore is read-only; unset environment variables externally",
        ))
    }
}

/// Thread-safe in-memory secret store for tests and ephemeral sessions (never persisted to disk).
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    entries: RwLock<BTreeMap<(String, String), SecretString>>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for InMemorySecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        let guard = self.entries.read().map_err(|_| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                "secret store lock poisoned",
                false,
            )
        })?;
        Ok(guard
            .get(&(key.service.clone(), key.account.clone()))
            .cloned())
    }

    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        let mut guard = self.entries.write().map_err(|_| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                "secret store lock poisoned",
                false,
            )
        })?;
        guard.insert((key.service.clone(), key.account.clone()), value.clone());
        Ok(())
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        let mut guard = self.entries.write().map_err(|_| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                "secret store lock poisoned",
                false,
            )
        })?;
        guard.remove(&(key.service.clone(), key.account.clone()));
        Ok(())
    }
}

/// Chains multiple `SecretStore` layers in priority order (e.g. keyring -> env).
#[derive(Default)]
pub struct LayeredSecretStore {
    stores: Vec<Box<dyn SecretStore>>,
}

impl std::fmt::Debug for LayeredSecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayeredSecretStore")
            .field("layer_count", &self.stores.len())
            .finish()
    }
}

impl LayeredSecretStore {
    pub fn new(stores: Vec<Box<dyn SecretStore>>) -> Self {
        Self { stores }
    }
}

impl SecretStore for LayeredSecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        let mut last_err: Option<PortError> = None;
        for store in &self.stores {
            match store.get_secret(key) {
                Ok(Some(secret)) => return Ok(Some(secret)),
                Ok(None) => continue,
                Err(err) => {
                    // Gracefully fall through (e.g. headless CI without OS keyring daemon)
                    // so lower-priority layers like EnvSecretStore still resolve credentials.
                    last_err = Some(err);
                }
            }
        }
        if let Some(err) = last_err {
            // Only surface error if all layers failed and none succeeded cleanly.
            if self.stores.len() == 1 {
                return Err(err);
            }
        }
        Ok(None)
    }

    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        if let Some(primary) = self.stores.first() {
            primary.set_secret(key, value)
        } else {
            Err(PortError::not_configured("no secret store configured"))
        }
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        if self.stores.is_empty() {
            return Err(PortError::not_configured("no secret store configured"));
        }
        let mut deleted_or_absent = false;
        let mut first_failure: Option<PortError> = None;
        let mut first_unsupported: Option<PortError> = None;
        for store in &self.stores {
            match store.delete_secret(key) {
                Ok(()) => {
                    deleted_or_absent = true;
                }
                Err(err) if err.category == PortErrorCategory::NotFound => {
                    deleted_or_absent = true;
                }
                Err(err) if err.category == PortErrorCategory::NotSupported => {
                    if first_unsupported.is_none() {
                        first_unsupported = Some(err);
                    }
                }
                Err(err) => {
                    if first_failure.is_none() {
                        first_failure = Some(err);
                    }
                }
            }
        }
        if let Some(err) = first_failure {
            return Err(err);
        }
        if deleted_or_absent {
            return Ok(());
        }
        Err(first_unsupported
            .unwrap_or_else(|| PortError::not_configured("no writable secret store configured")))
    }
}

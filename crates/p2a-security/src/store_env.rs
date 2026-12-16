//! BYOK secret store implementations: environment variables, in-memory (tests), and layered lookup.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use p2a_ports::{
    port_error_codes, PortError, PortErrorCategory, SecretKey, SecretReader, SecretString,
    SecretWriter,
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

impl SecretReader for EnvSecretStore {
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

impl SecretReader for InMemorySecretStore {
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
            .filter(|s| !s.expose_secret().trim().is_empty())
            .cloned())
    }
}

impl SecretWriter for InMemorySecretStore {
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        if value.expose_secret().trim().is_empty() {
            return Err(PortError::invalid_input("secret value must not be empty"));
        }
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

/// Chains prioritized secret readers (e.g. keyring -> env) and writable secret writers (`ADR-023`).
#[derive(Default)]
pub struct LayeredSecretStore {
    readers: Vec<Arc<dyn SecretReader>>,
    writers: Vec<Arc<dyn SecretWriter>>,
}

impl std::fmt::Debug for LayeredSecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayeredSecretStore")
            .field("reader_count", &self.readers.len())
            .field("writer_count", &self.writers.len())
            .finish()
    }
}

impl LayeredSecretStore {
    /// Constructs a layered secret store from explicit read and write chains.
    pub fn new(readers: Vec<Arc<dyn SecretReader>>, writers: Vec<Arc<dyn SecretWriter>>) -> Self {
        Self { readers, writers }
    }

    /// Appends a read-write secret store layer to both reader and writer chains.
    pub fn with_read_write<T: SecretReader + SecretWriter + 'static>(
        mut self,
        layer: Arc<T>,
    ) -> Self {
        self.readers
            .push(Arc::clone(&layer) as Arc<dyn SecretReader>);
        self.writers.push(layer as Arc<dyn SecretWriter>);
        self
    }

    /// Appends a read-only secret store layer (such as `EnvSecretStore`) to the reader chain.
    pub fn with_read_only<T: SecretReader + 'static>(mut self, layer: Arc<T>) -> Self {
        self.readers.push(layer as Arc<dyn SecretReader>);
        self
    }
}

impl SecretReader for LayeredSecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        let mut had_success = false;
        let mut last_err: Option<PortError> = None;
        for reader in &self.readers {
            match reader.get_secret(key) {
                Ok(Some(secret)) => return Ok(Some(secret)),
                Ok(None) => {
                    had_success = true;
                }
                Err(err) => {
                    // Gracefully fall through (e.g. headless CI without OS keyring daemon)
                    // so lower-priority layers like EnvSecretStore still resolve credentials.
                    last_err = Some(err);
                }
            }
        }
        if !had_success {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(None)
    }
}

impl SecretWriter for LayeredSecretStore {
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        if let Some(primary) = self.writers.first() {
            primary.set_secret(key, value)
        } else {
            Err(PortError::not_supported(
                "no writable secret store configured",
            ))
        }
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        if self.writers.is_empty() {
            return Err(PortError::not_supported(
                "no writable secret store configured",
            ));
        }
        let mut first_failure: Option<PortError> = None;
        for writer in &self.writers {
            match writer.delete_secret(key) {
                Ok(()) => {}
                Err(err) if err.category == PortErrorCategory::NotFound => {}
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
        Ok(())
    }
}

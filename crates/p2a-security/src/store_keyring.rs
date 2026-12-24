//! OS Keyring BYOK secret store (`os-keyring` opt-in feature, `AGENTS.md` §7.3 & §15).
//!
//! Uses Windows Credential Manager (`windows-native`), macOS Keychain (`apple-native`),
//! or Linux persistent kernel keyutils (`linux-native-sync-persistent`) under the `prompt2aws`
//! service namespace. Never included in default features so `p2a-security` defaults avoid OS keyring dependencies.

use p2a_ports::{
    port_error_codes, PortError, PortErrorCategory, SecretKey, SecretReader, SecretString,
    SecretWriter,
};

/// OS credential manager backed BYOK secret store.
#[derive(Debug, Clone)]
pub struct KeyringSecretStore {
    service_override: Option<String>,
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyringSecretStore {
    pub fn new() -> Self {
        Self {
            service_override: None,
        }
    }

    pub fn with_service(service: impl Into<String>) -> Self {
        Self {
            service_override: Some(service.into()),
        }
    }

    fn resolve_service<'a>(&'a self, key: &'a SecretKey) -> &'a str {
        self.service_override
            .as_deref()
            .unwrap_or(key.service.as_str())
    }

    fn open_entry(&self, key: &SecretKey) -> Result<keyring::Entry, PortError> {
        let service = self.resolve_service(key);
        keyring::Entry::new(service, &key.account).map_err(|err| {
            PortError::new(
                port_error_codes::NOT_CONFIGURED,
                PortErrorCategory::NotConfigured,
                format!("OS keyring unavailable for '{}': {err}", key.account),
                false,
            )
        })
    }
}

impl SecretReader for KeyringSecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        let entry = self.open_entry(key)?;
        match entry.get_password() {
            Ok(secret) if !secret.trim().is_empty() => Ok(Some(SecretString::new(secret))),
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(PortError::new(
                port_error_codes::NOT_CONFIGURED,
                PortErrorCategory::NotConfigured,
                format!("OS keyring lookup failed for '{}': {err}", key.account),
                false,
            )),
        }
    }
}

impl SecretWriter for KeyringSecretStore {
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        if value.expose_secret().trim().is_empty() {
            return Err(PortError::invalid_input("secret value must not be empty"));
        }
        let entry = self.open_entry(key)?;
        entry.set_password(value.expose_secret()).map_err(|err| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("OS keyring write failed for '{}': {err}", key.account),
                false,
            )
        })
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        let entry = self.open_entry(key)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("OS keyring delete failed for '{}': {err}", key.account),
                false,
            )),
        }
    }
}

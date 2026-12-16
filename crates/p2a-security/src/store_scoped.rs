//! Read-only single-key override secret store with optional fallback (`ADR-023`).
//!
//! Used when an AI provider profile or runtime request carries an explicit ephemeral
//! API key override scoped strictly to its expected provider key while optionally
//! delegating all other lookups to a backing [`SecretReader`].

use std::sync::Arc;

use p2a_ports::{PortError, SecretKey, SecretReader, SecretString};

/// Read-only [`SecretReader`] returning `secret` when `key == expected_key`, otherwise
/// delegating to `fallback` (or returning `Ok(None)` when absent).
#[derive(Clone)]
pub struct ScopedSingleKeySecretStore {
    expected_key: Option<SecretKey>,
    secret: Option<SecretString>,
    fallback: Option<Arc<dyn SecretReader>>,
}

impl std::fmt::Debug for ScopedSingleKeySecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScopedSingleKeySecretStore")
            .field("expected_key", &self.expected_key)
            .field("has_secret", &self.secret.is_some())
            .field("has_fallback", &self.fallback.is_some())
            .finish()
    }
}

impl ScopedSingleKeySecretStore {
    /// Creates a scoped read-only override store for `expected_key`.
    pub fn new(
        expected_key: Option<SecretKey>,
        secret: Option<SecretString>,
        fallback: Option<Arc<dyn SecretReader>>,
    ) -> Self {
        Self {
            expected_key,
            secret,
            fallback,
        }
    }
}

impl SecretReader for ScopedSingleKeySecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        if let Some(ref expected) = self.expected_key {
            if key == expected {
                if let Some(ref secret) = self.secret {
                    if !secret.expose_secret().trim().is_empty() {
                        return Ok(Some(secret.clone()));
                    }
                }
            }
        }
        if let Some(ref fallback) = self.fallback {
            return fallback.get_secret(key);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemorySecretStore;
    use p2a_ports::SecretWriter;

    #[test]
    fn scoped_store_returns_override_for_expected_key_and_delegates_others() {
        let fallback = Arc::new(InMemorySecretStore::new());
        let openai_key = SecretKey::provider_api_key("openai");
        let gemini_key = SecretKey::provider_api_key("gemini");

        assert!(fallback
            .set_secret(&openai_key, &SecretString::new("sk-fallback-openai"))
            .is_ok());
        assert!(fallback
            .set_secret(&gemini_key, &SecretString::new("gm-fallback-gemini"))
            .is_ok());

        let scoped = ScopedSingleKeySecretStore::new(
            Some(openai_key.clone()),
            Some(SecretString::new("sk-override-openai")),
            Some(Arc::clone(&fallback) as Arc<dyn SecretReader>),
        );

        let got_openai = scoped
            .get_secret(&openai_key)
            .ok()
            .flatten()
            .map(|s| s.expose_secret().to_string());
        assert_eq!(got_openai.as_deref(), Some("sk-override-openai"));

        let got_gemini = scoped
            .get_secret(&gemini_key)
            .ok()
            .flatten()
            .map(|s| s.expose_secret().to_string());
        assert_eq!(got_gemini.as_deref(), Some("gm-fallback-gemini"));

        let dbg = format!("{scoped:?}");
        assert!(!dbg.contains("sk-override-openai"));
    }

    #[test]
    fn scoped_store_without_fallback_returns_none_for_unmatched_keys() {
        let openai_key = SecretKey::provider_api_key("openai");
        let gemini_key = SecretKey::provider_api_key("gemini");
        let scoped = ScopedSingleKeySecretStore::new(
            Some(openai_key.clone()),
            Some(SecretString::new("sk-only")),
            None,
        );
        assert_eq!(
            scoped
                .get_secret(&openai_key)
                .ok()
                .flatten()
                .map(|s| s.expose_secret().to_string())
                .as_deref(),
            Some("sk-only")
        );
        assert_eq!(scoped.get_secret(&gemini_key).ok().flatten(), None);
    }
}

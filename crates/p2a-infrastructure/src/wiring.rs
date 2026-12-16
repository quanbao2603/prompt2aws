//! Internal composition helpers, outbound port wrappers, and [`InfraError`] used by
//! [`crate::AppContainer`] (`AGENTS.md` §16.0, `S2-3`, `S2-4`, `S2-7`).

use std::path::Path;
use std::sync::Arc;

use p2a_persistence::{PersistenceError, WorkspaceRuntimeDescriptorStore, WorkspaceWaiverRepo};
use p2a_ports::{
    EndpointUrlValidatorPort, ModelStorageMode, PortError, SecretReader,
    WorkspaceRuntimeDescriptor, WorkspaceRuntimeDescriptorPort, WorkspaceWaiverPort,
    WorkspaceWaiverRecord,
};
use p2a_security::{
    EnvSecretStore, InMemorySecretStore, KeyringSecretStore, LayeredSecretStore, OutboundNetPolicy,
    SecurityError,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InfraError {
    #[error("persistence initialization failed: {0}")]
    Persistence(#[from] PersistenceError),

    #[error("catalog initialization failed: {0}")]
    Catalog(String),

    #[error("security initialization failed: {0}")]
    Security(#[from] SecurityError),

    #[error("port error: {0}")]
    Port(#[from] PortError),
}

pub(crate) struct SecretLayerBundle {
    pub(crate) env_reader: Arc<dyn SecretReader>,
    pub(crate) persistent_primary: Arc<dyn SecretReader>,
    pub(crate) layered: Arc<LayeredSecretStore>,
    pub(crate) storage_mode: ModelStorageMode,
}

/// Builds the default production `LayeredSecretStore` layering OS Keyring (read+write) -> Environment Variables (read-only).
pub(crate) fn build_default_secret_store() -> Arc<LayeredSecretStore> {
    Arc::new(
        LayeredSecretStore::default()
            .with_read_write(Arc::new(KeyringSecretStore::new()))
            .with_read_only(Arc::new(EnvSecretStore::default())),
    )
}

/// Assembles the shared primary, environment, and layered secret stores for container composition.
pub(crate) fn build_secret_layer_bundle(disable_os_keyring: bool) -> SecretLayerBundle {
    let env_secret_store = Arc::new(EnvSecretStore::default());
    let env_reader = Arc::clone(&env_secret_store) as Arc<dyn SecretReader>;
    if disable_os_keyring {
        let mem = Arc::new(InMemorySecretStore::new());
        let layered = Arc::new(
            LayeredSecretStore::default()
                .with_read_write(Arc::clone(&mem))
                .with_read_only(env_secret_store),
        );
        SecretLayerBundle {
            env_reader,
            persistent_primary: mem as Arc<dyn SecretReader>,
            layered,
            storage_mode: ModelStorageMode::Memory,
        }
    } else {
        SecretLayerBundle {
            env_reader,
            persistent_primary: Arc::new(KeyringSecretStore::new()) as Arc<dyn SecretReader>,
            layered: build_default_secret_store(),
            storage_mode: ModelStorageMode::Keyring,
        }
    }
}

/// Composite [`EndpointUrlValidatorPort`] delegating AI provider URL validation to
/// `DefaultAiProviderFactory` and validating `"loopback_http"` endpoints through
/// `p2a_security::OutboundNetPolicy` (`S2-4`).
pub(crate) struct CompositeEndpointValidator {
    ai_validator: Arc<dyn EndpointUrlValidatorPort>,
}

impl CompositeEndpointValidator {
    pub(crate) fn new(ai_validator: Arc<dyn EndpointUrlValidatorPort>) -> Self {
        Self { ai_validator }
    }
}

impl EndpointUrlValidatorPort for CompositeEndpointValidator {
    fn normalize_and_validate_endpoint(
        &self,
        protocol: &str,
        raw_url: &str,
    ) -> Result<String, PortError> {
        if protocol == "loopback_http" {
            return validate_loopback_http_with_policy(raw_url);
        }
        self.ai_validator
            .normalize_and_validate_endpoint(protocol, raw_url)
    }
}

fn validate_loopback_http_with_policy(raw_url: &str) -> Result<String, PortError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) || trimmed.contains(' ')
    {
        return Err(PortError::invalid_input(
            "invalid loopback_http endpoint URL",
        ));
    }
    let Some(rest) = trimmed.strip_prefix("http://") else {
        return Err(if trimmed.contains("://") {
            PortError::policy_denied("loopback_http endpoint must use loopback http://")
        } else {
            PortError::invalid_input("loopback_http endpoint must start with http://")
        });
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err(PortError::invalid_input(
            "loopback_http endpoint missing host",
        ));
    }
    if authority.contains('@') {
        return Err(PortError::policy_denied(
            "userinfo credentials are forbidden in loopback_http endpoint URL",
        ));
    }
    let port = extract_loopback_port(authority)?;
    let validated = OutboundNetPolicy::for_loopback_test(port)
        .validate_url(trimmed)
        .map_err(|err| {
            if err.code == p2a_security::security_error_codes::INVALID_URL {
                PortError::invalid_input(err.to_string())
            } else {
                PortError::policy_denied(err.to_string())
            }
        })?;
    Ok(validated.url.trim_end_matches('/').to_string())
}

fn extract_loopback_port(authority: &str) -> Result<u16, PortError> {
    let port_str = if let Some(after) = authority.strip_prefix('[') {
        let Some(end) = after.find(']') else {
            return Err(PortError::invalid_input(
                "malformed IPv6 literal in loopback_http URL",
            ));
        };
        let trailing = &after[end + 1..];
        if trailing.is_empty() {
            None
        } else if let Some(p) = trailing.strip_prefix(':') {
            Some(p)
        } else {
            return Err(PortError::invalid_input(
                "unexpected suffix after IPv6 literal",
            ));
        }
    } else {
        authority.rsplit_once(':').map(|(_, p)| p)
    };
    match port_str {
        None => Ok(80),
        Some(p) => {
            let port = p
                .parse::<u16>()
                .map_err(|_| PortError::invalid_input("invalid TCP port in loopback_http URL"))?;
            if port == 0 {
                return Err(PortError::invalid_input("TCP port 0 is not permitted"));
            }
            Ok(port)
        }
    }
}

/// Read-only wrapper enforcing zero writes on waivers in `build_read_existing` mode (`SPEC.md §3.4`).
pub(crate) struct ReadOnlyWaiverGuard(pub(crate) WorkspaceWaiverRepo);

impl WorkspaceWaiverPort for ReadOnlyWaiverGuard {
    fn load_waivers(
        &self,
        rel_path: &str,
    ) -> Result<(bool, Vec<WorkspaceWaiverRecord>), PortError> {
        self.0.load_waivers(rel_path)
    }

    fn save_waivers_atomic(
        &self,
        _rel_path: &str,
        _waivers: &[WorkspaceWaiverRecord],
    ) -> Result<(), PortError> {
        Err(PortError::policy_denied(
            "waiver writes are disabled in read-existing mode",
        ))
    }
}

/// Read-only wrapper enforcing zero writes on `.prompt2aws/server-runtime.json` in `build_read_existing` mode (`SPEC.md §3.4`).
pub(crate) struct ReadOnlyRuntimeDescriptorGuard(pub(crate) WorkspaceRuntimeDescriptorStore);

impl WorkspaceRuntimeDescriptorPort for ReadOnlyRuntimeDescriptorGuard {
    fn write_descriptor(&self, _descriptor: &WorkspaceRuntimeDescriptor) -> Result<(), PortError> {
        Err(PortError::policy_denied(
            "runtime descriptor writes are disabled in read-existing mode",
        ))
    }

    fn read_descriptor(&self) -> Result<Option<WorkspaceRuntimeDescriptor>, PortError> {
        self.0.read_descriptor()
    }

    fn cleanup_descriptor(&self, _expected_instance_id: &str) -> Result<(), PortError> {
        Err(PortError::policy_denied(
            "runtime descriptor cleanup is disabled in read-existing mode",
        ))
    }
}

/// Internal composition factory for optional sandboxed `terraform validate -json` CLI validator (`ECA-3`).
pub(crate) fn build_iac_cli_validator(
    binary_path: &Path,
) -> Result<Box<dyn p2a_ports::IacCliValidatorPort>, PortError> {
    Ok(Box::new(p2a_adapters::SandboxedIacCliValidator::new(
        binary_path,
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2a_adapters::MockAiAdapter;
    use p2a_ports::{AiProviderFactoryPort, PortErrorCategory};
    use std::sync::RwLock;

    #[test]
    fn composite_endpoint_validator_enforces_loopback_http_and_ssrf_policy() -> Result<(), PortError>
    {
        let ai_factory: Arc<dyn EndpointUrlValidatorPort> =
            Arc::new(p2a_adapters::DefaultAiProviderFactory::new(
                Arc::new(EnvSecretStore::default()),
                Arc::new(RwLock::new(None)),
            )) as Arc<dyn EndpointUrlValidatorPort>;
        let validator = CompositeEndpointValidator::new(ai_factory);

        assert_eq!(
            validator.normalize_and_validate_endpoint("loopback_http", "http://127.0.0.1:4566/")?,
            "http://127.0.0.1:4566"
        );
        assert_eq!(
            validator.normalize_and_validate_endpoint("loopback_http", "http://localhost:4566")?,
            "http://localhost:4566"
        );
        assert_eq!(
            validator.normalize_and_validate_endpoint("loopback_http", "http://[::1]:4566")?,
            "http://[::1]:4566"
        );

        let ssrf = validator
            .normalize_and_validate_endpoint("loopback_http", "http://169.254.169.254/latest")
            .err()
            .ok_or_else(|| PortError::invalid_input("expected IMDS rejection"))?;
        assert_eq!(ssrf.category, PortErrorCategory::PolicyDenied);

        let bad_scheme = validator
            .normalize_and_validate_endpoint("loopback_http", "https://127.0.0.1:4566")
            .err()
            .ok_or_else(|| PortError::invalid_input("expected https rejection"))?;
        assert_eq!(bad_scheme.category, PortErrorCategory::PolicyDenied);

        let no_scheme = validator
            .normalize_and_validate_endpoint("loopback_http", "not-a-url")
            .err()
            .ok_or_else(|| PortError::invalid_input("expected syntax rejection"))?;
        assert_eq!(no_scheme.category, PortErrorCategory::InvalidInput);

        // Verify AI provider protocol delegates cleanly to inner DefaultAiProviderFactory.
        let _unused = MockAiAdapter::deterministic_offline();
        let _unused_factory_check: fn(
            &p2a_adapters::DefaultAiProviderFactory,
        ) -> &dyn AiProviderFactoryPort = |f| f;
        assert!(validator
            .normalize_and_validate_endpoint("openai", "http://169.254.169.254/v1")
            .is_err());
        Ok(())
    }
}

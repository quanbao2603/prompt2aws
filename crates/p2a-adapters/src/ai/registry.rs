//! Declarative Open/Closed AI provider descriptor & runtime registry (`S3-4`, `ADR-024`).
//!
//! Eliminates all scattered `match provider` / `match protocol` chains across factory
//! construction, endpoint normalization, secret-key resolution, and connectivity probes.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use p2a_ports::{AiProviderCapabilities, AiProviderPort, BoxFuture, PortError, SecretReader};
use p2a_security::OutboundNetPolicy;

use super::probe::{AiProbeOptions, AiProbeResult, ProbeContext};
use super::registry_builtins::register_builtin_providers;
use crate::shared::http_transport::AiHttpConfig;

/// Input arguments passed to [`AiProviderDescriptor::factory`].
#[derive(Clone)]
pub struct AiFactoryBuildArgs {
    pub model: Option<String>,
    pub endpoint_override: Option<String>,
    pub aws_region: Option<String>,
    pub secret_store: Arc<dyn SecretReader>,
    pub http_cfg: AiHttpConfig,
    pub policy_override: Option<OutboundNetPolicy>,
}

impl std::fmt::Debug for AiFactoryBuildArgs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiFactoryBuildArgs")
            .field("model", &self.model)
            .field("has_endpoint_override", &self.endpoint_override.is_some())
            .field("aws_region", &self.aws_region)
            .field("has_policy_override", &self.policy_override.is_some())
            .finish_non_exhaustive()
    }
}

/// Factory function pointer constructing a concrete [`AiProviderPort`] adapter.
pub type AiProviderFactoryFn =
    fn(&AiFactoryBuildArgs) -> Result<Box<dyn AiProviderPort>, PortError>;

/// Async probe function pointer executing a bounded connectivity test for a registered provider.
pub type AiProviderProbeFn = for<'a> fn(
    &'a AiProviderDescriptor,
    &'a ProbeContext<'a>,
    &'a AiProbeOptions<'a>,
) -> BoxFuture<'a, Result<AiProbeResult, PortError>>;

/// Declarative runtime descriptor unifying capabilities, endpoint normalization, secret key,
/// adapter construction, and connectivity probing for a single AI provider (`S3-4`).
#[derive(Clone)]
pub struct AiProviderDescriptor {
    pub id: &'static str,
    pub protocol: &'static str,
    pub display_name: &'static str,
    pub default_endpoint: Option<&'static str>,
    pub default_capabilities: AiProviderCapabilities,
    pub supports_custom_endpoint: bool,
    pub api_key_secret_name: Option<&'static str>,
    pub normalize_endpoint: Option<fn(&str) -> String>,
    pub default_net_policy: fn() -> OutboundNetPolicy,
    pub factory: AiProviderFactoryFn,
    pub probe: AiProviderProbeFn,
}

impl std::fmt::Debug for AiProviderDescriptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiProviderDescriptor")
            .field("id", &self.id)
            .field("protocol", &self.protocol)
            .field("default_endpoint", &self.default_endpoint)
            .field("supports_custom_endpoint", &self.supports_custom_endpoint)
            .field("api_key_secret_name", &self.api_key_secret_name)
            .finish()
    }
}

/// Open/Closed registry of concrete AI provider descriptors (`S3-4`).
#[derive(Debug, Clone, Default)]
pub struct AiProviderRegistry {
    descriptors: BTreeMap<String, AiProviderDescriptor>,
    aliases: BTreeMap<String, String>,
}

impl AiProviderRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Registers (or replaces) a provider descriptor and optional alias keys.
    pub fn register(&mut self, descriptor: AiProviderDescriptor) -> &mut Self {
        let key = descriptor.id.trim().to_ascii_lowercase();
        let proto = descriptor.protocol.trim().to_ascii_lowercase();
        if !proto.is_empty() && proto != key {
            self.aliases.insert(proto, key.clone());
        }
        self.descriptors.insert(key, descriptor);
        self
    }

    pub fn register_alias(
        &mut self,
        alias: impl Into<String>,
        target_id: impl Into<String>,
    ) -> &mut Self {
        self.aliases.insert(
            alias.into().trim().to_ascii_lowercase(),
            target_id.into().trim().to_ascii_lowercase(),
        );
        self
    }

    pub fn get(&self, id_or_alias: &str) -> Option<&AiProviderDescriptor> {
        let norm = id_or_alias.trim().to_ascii_lowercase();
        let canonical = self.aliases.get(&norm).map(String::as_str).unwrap_or(&norm);
        self.descriptors.get(canonical)
    }

    pub fn ids(&self) -> Vec<&str> {
        self.descriptors.values().map(|d| d.id).collect()
    }

    pub fn supported_ids_label(&self) -> String {
        self.ids().join(" | ")
    }

    /// Returns the shared process-wide registry seeded with all 7 built-in providers.
    pub fn default_registry() -> &'static Self {
        static REGISTRY: OnceLock<AiProviderRegistry> = OnceLock::new();
        REGISTRY.get_or_init(Self::with_builtin_providers)
    }

    /// Constructs a fresh registry pre-populated with all 7 built-in AI providers.
    pub fn with_builtin_providers() -> Self {
        let mut reg = Self::empty();
        register_builtin_providers(&mut reg);
        reg
    }
}

#[cfg(test)]
mod tests {
    use p2a_ports::{builtin_ai_provider_secret_key, NeverCancelled, BUILTIN_AI_PROVIDERS};
    use p2a_security::InMemorySecretStore;

    use super::*;
    use crate::ai::mock::MockAiAdapter;

    #[test]
    fn default_registry_covers_all_builtin_provider_metadata_with_parity(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let reg = AiProviderRegistry::default_registry();
        for meta in BUILTIN_AI_PROVIDERS {
            let desc = reg
                .get(meta.id)
                .ok_or_else(|| format!("missing descriptor for '{}'", meta.id))?;
            assert_eq!(desc.id, meta.id);
            assert_eq!(desc.protocol, meta.protocol);
            assert_eq!(desc.default_endpoint, meta.default_endpoint);
            assert_eq!(desc.supports_custom_endpoint, meta.supports_custom_endpoint);
            assert_eq!(desc.api_key_secret_name, meta.api_key_secret_name);
            assert_eq!(
                builtin_ai_provider_secret_key(desc.id).is_some(),
                meta.api_key_secret_name.is_some()
            );
        }
        assert!(reg.get("").is_some());
        Ok(())
    }

    #[test]
    fn custom_descriptor_registers_open_closed_for_factory_and_probe(
    ) -> Result<(), Box<dyn std::error::Error>> {
        fn build_custom(args: &AiFactoryBuildArgs) -> Result<Box<dyn AiProviderPort>, PortError> {
            let _ = args;
            Ok(Box::new(MockAiAdapter::deterministic_offline()))
        }
        fn probe_custom<'a>(
            desc: &'a AiProviderDescriptor,
            ctx: &'a ProbeContext<'a>,
            _opts: &'a AiProbeOptions<'a>,
        ) -> BoxFuture<'a, Result<AiProbeResult, PortError>> {
            Box::pin(
                async move { Ok(ctx.result(desc.id, true, "connected", "Custom provider ready.")) },
            )
        }

        let mut reg = AiProviderRegistry::with_builtin_providers();
        reg.register(AiProviderDescriptor {
            id: "custom_gateway",
            protocol: "custom_gateway",
            display_name: "Custom Gateway",
            default_endpoint: Some("https://llm.example.com/v1"),
            default_capabilities: AiProviderCapabilities {
                provider_id: "custom_gateway".to_string(),
                model_id: "custom-1".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 32_768,
                max_output_tokens: 4_096,
                network_state: p2a_ports::NetworkState::OnlineRequired,
                data_residency: "custom".to_string(),
            },
            supports_custom_endpoint: true,
            api_key_secret_name: None,
            normalize_endpoint: None,
            default_net_policy: OutboundNetPolicy::for_openai_compatible,
            factory: build_custom,
            probe: probe_custom,
        });

        let desc = reg
            .get("custom_gateway")
            .ok_or("custom_gateway registered")?;
        let store: Arc<dyn SecretReader> = Arc::new(InMemorySecretStore::default());
        let adapter = (desc.factory)(&AiFactoryBuildArgs {
            model: None,
            endpoint_override: None,
            aws_region: None,
            secret_store: Arc::clone(&store),
            http_cfg: AiHttpConfig::default(),
            policy_override: None,
        })?;
        assert_eq!(adapter.provider_id(), "mock");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let probe_res = rt.block_on(async {
            let ctx = ProbeContext {
                model: None,
                secret_store: store,
                policy_override: None,
                cancel: &NeverCancelled,
                started: std::time::Instant::now(),
            };
            let opts = AiProbeOptions {
                provider: "custom_gateway",
                model: None,
                ollama_endpoint: None,
                openai_compatible_base_url: None,
                aws_region: None,
                secret_store: Arc::new(InMemorySecretStore::default()),
                policy_override: None,
            };
            (desc.probe)(desc, &ctx, &opts).await
        })?;
        assert!(probe_res.ok);
        assert_eq!(probe_res.provider, "custom_gateway");
        Ok(())
    }
}

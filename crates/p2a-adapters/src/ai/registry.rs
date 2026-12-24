//! Declarative Open/Closed AI provider descriptor, probe context, and runtime registry (`S3-4`, `ADR-024`).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use p2a_ports::{
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, PortError,
    PortErrorCategory, ReasoningEffort, SecretKey, SecretReader,
};
use p2a_security::OutboundNetPolicy;

use super::capabilities::build_probe_request_with_effort;
use crate::shared::http_transport::{get_secret_nonblocking, AiHttpConfig};

/// Machine-readable connectivity probe result returned by `/api/v1/session/byok/test`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AiProbeResult {
    pub provider: String,
    pub ok: bool,
    /// `"connected" | "missing_key" | "unreachable" | "auth_failed" | "invalid_url"`
    pub status: String,
    pub message: String,
    pub latency_ms: u64,
}

/// Shared bounded execution context passed into registered AI provider probe handlers.
pub struct ProbeContext<'a> {
    pub model: Option<String>,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub secret_store: Arc<dyn SecretReader>,
    pub policy_override: Option<OutboundNetPolicy>,
    pub cancel: &'a dyn CancellationCheck,
    pub started: Instant,
}

impl std::fmt::Debug for ProbeContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeContext")
            .field("model", &self.model)
            .field("reasoning_effort", &self.reasoning_effort)
            .field("has_policy_override", &self.policy_override.is_some())
            .finish_non_exhaustive()
    }
}

impl ProbeContext<'_> {
    pub fn result(
        &self,
        provider: &str,
        ok: bool,
        status: &str,
        message: impl Into<String>,
    ) -> AiProbeResult {
        AiProbeResult {
            provider: provider.to_string(),
            ok,
            status: status.to_string(),
            message: message.into(),
            latency_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    }

    pub(crate) fn classify_error(&self, provider: &str, err: &PortError) -> AiProbeResult {
        let status = match err.category {
            PortErrorCategory::Auth => "auth_failed",
            PortErrorCategory::NotConfigured => "missing_key",
            PortErrorCategory::PolicyDenied => "invalid_url",
            _ => "unreachable",
        };
        let redactor = p2a_security::Redactor::new();
        let (clean, _) = redactor.redact_text(&err.message);
        self.result(provider, false, status, clean)
    }

    pub(crate) async fn check_key(
        &self,
        key: SecretKey,
        provider: &str,
        missing_message: &str,
    ) -> Result<Option<AiProbeResult>, PortError> {
        let has_key = get_secret_nonblocking(&self.secret_store, key)
            .await?
            .is_some();
        if !has_key {
            return Ok(Some(self.result(
                provider,
                false,
                "missing_key",
                missing_message,
            )));
        }
        Ok(None)
    }

    pub(crate) async fn run_adapter(
        &self,
        provider: &str,
        connected_prefix: &str,
        adapter: &dyn AiProviderPort,
    ) -> AiProbeResult {
        let req =
            build_probe_request_with_effort(provider, self.model.clone(), self.reasoning_effort);
        match adapter
            .complete(req, p2a_ports::AiExecutionHooks::default(), self.cancel)
            .await
        {
            Ok(resp) => self.result(
                provider,
                true,
                "connected",
                format!("{connected_prefix} ({}).", resp.model_id),
            ),
            Err(err) => self.classify_error(provider, &err),
        }
    }
}

/// Options for [`super::probe::probe_ai_provider_with_options`].
pub struct AiProbeOptions<'a> {
    pub provider: &'a str,
    pub model: Option<String>,
    pub ollama_endpoint: Option<String>,
    pub openai_compatible_base_url: Option<String>,
    pub aws_region: Option<String>,
    pub secret_store: Arc<dyn SecretReader>,
    pub policy_override: Option<OutboundNetPolicy>,
    pub reasoning_effort: Option<ReasoningEffort>,
}

impl std::fmt::Debug for AiProbeOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiProbeOptions")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("ollama_endpoint", &self.ollama_endpoint)
            .field(
                "openai_compatible_base_url",
                &self.openai_compatible_base_url,
            )
            .field("aws_region", &self.aws_region)
            .field("reasoning_effort", &self.reasoning_effort)
            .field("has_policy_override", &self.policy_override.is_some())
            .finish_non_exhaustive()
    }
}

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
}

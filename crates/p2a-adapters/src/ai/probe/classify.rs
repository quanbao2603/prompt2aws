use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{
    AiCompletionRequest, AiExecutionHooks, AiProviderPort, CancellationCheck, PortError,
    PortErrorCategory, ReasoningEffort, SecretKey, SecretReader,
};
use p2a_security::{OutboundNetPolicy, Redactor};
use serde::{Deserialize, Serialize};

use crate::shared::http_transport::{get_secret_nonblocking, AiHttpConfig};

pub const OLLAMA_PROBE_TIMEOUT_SECS: u64 = 3;
pub const CLOUD_PROBE_TIMEOUT_SECS: u64 = 10;
pub(super) const PROBE_MAX_RESPONSE_BYTES: usize = 256 * 1024;
pub(super) const DEFAULT_OLLAMA_TAGS_URL: &str = "http://127.0.0.1:11434/api/tags";

/// Machine-readable connectivity probe result returned by `/api/v1/session/byok/test`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub secret_store: Arc<dyn SecretReader>,
    pub policy_override: Option<OutboundNetPolicy>,
    pub cancel: &'a dyn CancellationCheck,
    pub started: Instant,
}

impl std::fmt::Debug for ProbeContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeContext")
            .field("model", &self.model)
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
        self.result(provider, false, status, redact_message(&err.message))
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
        let req = build_tiny_probe_request(provider, self.model.clone());
        match adapter
            .complete(req, AiExecutionHooks::default(), self.cancel)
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

pub(crate) fn redact_message(raw: &str) -> String {
    let redactor = Redactor::new();
    let (clean, _) = redactor.redact_text(raw);
    clean
}

pub fn build_tiny_probe_request(provider: &str, model: Option<String>) -> AiCompletionRequest {
    AiCompletionRequest {
        request_id: format!("probe-{provider}"),
        model: model.filter(|m| !m.trim().is_empty()),
        system_prompt: "Reply with OK.".to_string(),
        user_prompt: "ping".to_string(),
        max_output_tokens: 128,
        temperature_tenths: 0,
        expect_json: false,
        image_attachments: Vec::new(),
        reasoning_effort: Some(ReasoningEffort::Low),
    }
}

pub fn cloud_probe_http_cfg() -> AiHttpConfig {
    AiHttpConfig {
        connect_timeout: Duration::from_secs(5),
        total_timeout: Duration::from_secs(CLOUD_PROBE_TIMEOUT_SECS),
        max_retries: 0,
        max_response_bytes: PROBE_MAX_RESPONSE_BYTES,
        ..AiHttpConfig::default()
    }
}

pub(crate) fn derive_ollama_tags_url(ollama_endpoint: Option<&str>) -> String {
    let Some(raw) = ollama_endpoint.map(str::trim).filter(|s| !s.is_empty()) else {
        return DEFAULT_OLLAMA_TAGS_URL.to_string();
    };
    if raw.ends_with("/api/tags") {
        return raw.to_string();
    }
    if let Some(prefix) = raw.strip_suffix("/api/chat") {
        return format!("{prefix}/api/tags");
    }
    if let Some(prefix) = raw.strip_suffix("/api/generate") {
        return format!("{prefix}/api/tags");
    }
    format!("{}/api/tags", raw.trim_end_matches('/'))
}

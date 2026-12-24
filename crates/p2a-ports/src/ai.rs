//! Pure `AiProviderPort` contract (zero HTTP, OS, or Tokio runtime dependencies).

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::{port_error_codes, PortError, PortErrorCategory};
use crate::runtime_workspace::CancellationCheck;
use crate::runtime_workspace::NetworkState;
use crate::security::SecretString;

/// Runtime-independent boxed future for async hexagonal ports.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Declared capabilities and residency metadata recorded on every AI proposal/audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProviderCapabilities {
    pub provider_id: String,
    pub model_id: String,
    pub supports_structured_json: bool,
    pub supports_vision: bool,
    pub supports_tool_calls: bool,
    pub supports_streaming: bool,
    pub max_context_bytes: usize,
    pub max_output_tokens: u32,
    pub network_state: NetworkState,
    pub data_residency: String,
}

/// Canonical `provider_options` key specifying AWS region for AWS-backed providers (`bedrock`).
pub const AI_PROVIDER_OPTION_AWS_REGION: &str = "aws_region";

/// Allowed MIME types for Vision / Image-to-Architecture uploads.
pub const ALLOWED_IMAGE_MIME_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp"];

/// Maximum base64 character length (~4 MiB raw image payload).
pub const MAX_IMAGE_BASE64_BYTES: usize = 5_600_000;

/// Validated inline image attachment for multimodal Vision-to-Architecture requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiImageAttachment {
    pub mime_type: String,
    pub base64_data: String,
}

impl AiImageAttachment {
    /// Validates MIME allowlist, base64 character hygiene, and ~4 MiB size budget.
    pub fn validate(&self) -> Result<(), PortError> {
        let mime = self.mime_type.trim().to_ascii_lowercase();
        if !ALLOWED_IMAGE_MIME_TYPES.contains(&mime.as_str()) {
            return Err(PortError::invalid_input(format!(
                "unsupported image mime_type '{}'; expected image/png, image/jpeg, or image/webp",
                self.mime_type
            )));
        }
        let data = self.base64_data.trim();
        if data.is_empty() {
            return Err(PortError::invalid_input(
                "image base64_data must not be empty",
            ));
        }
        if data.len() > MAX_IMAGE_BASE64_BYTES {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!(
                    "image base64_data exceeds maximum budget ({} > {} bytes, ~4 MiB raw)",
                    data.len(),
                    MAX_IMAGE_BASE64_BYTES
                ),
                false,
            ));
        }
        if data.starts_with("data:") {
            return Err(PortError::invalid_input(
                "image base64_data must be raw base64 without a 'data:...;base64,' URI prefix",
            ));
        }
        if !data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
        {
            return Err(PortError::invalid_input(
                "image base64_data contains invalid non-base64 characters",
            ));
        }
        Ok(())
    }

    /// Returns a normalized copy (lowercased MIME, trimmed base64) after validating.
    pub fn normalized(&self) -> Result<Self, PortError> {
        self.validate()?;
        Ok(Self {
            mime_type: self.mime_type.trim().to_ascii_lowercase(),
            base64_data: self.base64_data.trim().to_string(),
        })
    }
}

/// Optional thinking / reasoning effort override configured per model profile (`Wave U8 / P1-4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    #[default]
    Auto,
    None,
    Low,
    Medium,
    High,
}

impl ReasoningEffort {
    /// Canonical lowercase wire/persistence representation.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::None => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Parses user/API/SQLite text (`"off"` is accepted as an alias for `None`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "none" | "off" => Some(Self::None),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

/// Redacted, bounded structured completion request sent to an AI provider adapter.
///
/// Providers NEVER receive raw `ArchitectureDocument`, `layout_overrides`, Draw.io XML,
/// or unredacted secrets (`AGENTS.md` §5 & §7).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCompletionRequest {
    pub request_id: String,
    pub model: Option<String>,
    pub system_prompt: String,
    pub user_prompt: String,
    pub max_output_tokens: u32,
    pub temperature_tenths: u8,
    pub expect_json: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_attachments: Vec<AiImageAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub total_tokens: Option<u32>,
}

/// Raw textual JSON payload returned by an AI provider before `p2a-schema` wire firewalling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCompletionResponse {
    pub provider_id: String,
    pub model_id: String,
    pub request_id: String,
    pub content: String,
    pub usage: TokenUsage,
}

/// Safe, secret-free retry telemetry emitted before provider backoff sleeps (`WL-4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiRetryAttemptEvent {
    pub attempt: u8,
    pub max_attempts: u8,
    pub status_code: Option<u16>,
    pub delay_ms: u64,
    pub retryable: bool,
    pub message: String,
}

/// Pure synchronous observer notified before bounded provider retry backoff sleeps.
pub trait AiRetryObserver: Send + Sync {
    fn on_retry(&self, event: &AiRetryAttemptEvent);
}

/// Pure synchronous callback sink receiving incremental text deltas during streaming AI completion.
pub trait AiDeltaSink: Send + Sync {
    fn on_delta(&self, delta: &str);
}

/// Execution telemetry and optional streaming hooks supplied to `AiProviderPort::complete` (`ADR-023`).
#[derive(Clone, Default)]
pub struct AiExecutionHooks {
    pub observer: Option<Arc<dyn AiRetryObserver>>,
    pub delta_sink: Option<Arc<dyn AiDeltaSink>>,
    pub require_streaming: bool,
}

impl fmt::Debug for AiExecutionHooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiExecutionHooks")
            .field("has_observer", &self.observer.is_some())
            .field("has_delta_sink", &self.delta_sink.is_some())
            .field("require_streaming", &self.require_streaming)
            .finish()
    }
}

/// Single-purpose outbound port for structured LLM completions (`ADR-023`).
pub trait AiProviderPort: Send + Sync {
    /// Returns the canonical provider slug (e.g. `"openai"`, `"gemini"`).
    fn provider_id(&self) -> &str;

    /// Returns `true` when this adapter executes deterministic offline logic without network egress.
    fn is_deterministic_offline(&self) -> bool {
        false
    }

    /// Returns static capability flags for this provider + active model.
    fn capabilities(&self) -> AiProviderCapabilities;

    /// Executes a structured completion with optional retry observer and streaming delta sink.
    /// Implementors that do not support streaming MUST return `PortError::not_supported` when
    /// `hooks.require_streaming` is `true` instead of silently ignoring `hooks.delta_sink`.
    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>>;
}

/// Bounded connectivity probe request for an AI provider (`P1-3`, `ADR-023`).
///
/// Intentionally does not implement `Serialize`/`Deserialize` because it may hold
/// an ephemeral zeroizing `api_key_override` (`AGENTS.md` §7.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiProbeRequest {
    pub provider: String,
    pub model: Option<String>,
    pub endpoint_override: Option<String>,
    pub provider_options: BTreeMap<String, String>,
    pub api_key_override: Option<SecretString>,
    /// When `true`, falls back to the wired `SecretReader` if `api_key_override` is `None`.
    pub allow_default_secret_store: bool,
    /// Optional thinking / reasoning effort override honored during connectivity probes.
    pub reasoning_effort: Option<ReasoningEffort>,
}

/// Machine-readable, redacted connectivity probe outcome (`P1-3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProbeResponse {
    pub provider: String,
    pub ok: bool,
    /// `"connected" | "missing_key" | "unreachable" | "auth_failed" | "invalid_url"`
    pub status: String,
    pub message: String,
    pub latency_ms: u64,
}

/// Single-purpose outbound port for bounded AI provider connectivity probes (`P1-3`).
pub trait AiProviderProbePort: Send + Sync {
    fn probe_provider<'a>(
        &'a self,
        req: AiProbeRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiProbeResponse, PortError>>;
}

/// Request specifying an AI provider adapter to build via `AiProviderFactoryPort` (`P1-3`, `ADR-023`).
///
/// Intentionally does not implement `Serialize`/`Deserialize` because it may carry
/// an ephemeral zeroizing `api_key_override` (`AGENTS.md` §7.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiProviderBuildRequest {
    pub provider: String,
    pub model: Option<String>,
    pub endpoint_override: Option<String>,
    pub provider_options: BTreeMap<String, String>,
    pub api_key_override: Option<SecretString>,
    /// When `true`, falls back to the wired `SecretReader` if `api_key_override` is `None`.
    pub allow_default_secret_store: bool,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub max_output_tokens: Option<u32>,
}

/// Single-purpose factory port building `Arc<dyn AiProviderPort>` without exposing concrete
/// outbound adapter types to `p2a-application` or inbound apps (`P1-3`, `ADR-023`).
pub trait AiProviderFactoryPort: Send + Sync {
    /// Builds a ready-to-call AI provider instance for `req`.
    fn build_provider(
        &self,
        req: &AiProviderBuildRequest,
    ) -> Result<Arc<dyn AiProviderPort>, PortError>;
}

/// Single-purpose port normalizing and SSRF-validating custom AI endpoint URLs (`ADR-023`).
pub trait EndpointUrlValidatorPort: Send + Sync {
    /// Normalizes and validates an outbound endpoint URL for `protocol` under the active
    /// SSRF policy without exposing outer network-policy types to pure crates.
    fn normalize_and_validate_endpoint(
        &self,
        protocol: &str,
        raw_url: &str,
    ) -> Result<String, PortError>;
}

//! Bounded BYOK & local provider connectivity probe (`POST /api/v1/session/byok/test`).
//!
//! Strictly enforces SSRF policy, tiny bounded timeouts, zero retries, non-blocking secret
//! lookups, and redaction of all error payloads so API keys never leak into HTTP responses
//! or logs (`AGENTS.md` §7.3 & §15, `P1-6`, `P2-2`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{
    AiCompletionRequest, AiProviderPort, NeverCancelled, PortError, PortErrorCategory, SecretKey,
    SecretStore,
};
use p2a_security::{OutboundNetPolicy, Redactor};
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};

use crate::ai::anthropic_compatible::{
    normalize_anthropic_endpoint, AnthropicCompatibleAdapter, DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT,
};
use crate::ai::gemini::GeminiAdapter;
use crate::ai::http_transport::{
    build_http_client, get_bounded, get_secret_nonblocking, validate_url_with_dns_async,
    AiHttpConfig,
};
use crate::ai::openai::{OpenAiAdapter, DEFAULT_OPENAI_ENDPOINT};
use crate::ai::openai_compatible::{
    normalize_openai_compatible_endpoint, OpenAiCompatibleAdapter,
    DEFAULT_OPENAI_COMPATIBLE_ENDPOINT,
};

pub const OLLAMA_PROBE_TIMEOUT_SECS: u64 = 3;
pub const CLOUD_PROBE_TIMEOUT_SECS: u64 = 10;
const PROBE_MAX_RESPONSE_BYTES: usize = 256 * 1024;
const DEFAULT_OLLAMA_TAGS_URL: &str = "http://127.0.0.1:11434/api/tags";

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

struct ProbeContext {
    model: Option<String>,
    secret_store: Arc<dyn SecretStore>,
    policy_override: Option<OutboundNetPolicy>,
    started: Instant,
}

impl ProbeContext {
    fn result(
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

    fn classify_error(&self, provider: &str, err: &PortError) -> AiProbeResult {
        let status = match err.category {
            PortErrorCategory::Auth => "auth_failed",
            PortErrorCategory::NotConfigured => "missing_key",
            PortErrorCategory::PolicyDenied => "invalid_url",
            _ => "unreachable",
        };
        self.result(provider, false, status, redact_message(&err.message))
    }

    async fn check_key(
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

    async fn run_adapter(
        &self,
        provider: &str,
        connected_prefix: &str,
        adapter: &dyn AiProviderPort,
    ) -> AiProbeResult {
        let req = build_tiny_probe_request(provider, self.model.clone());
        match adapter.complete_structured(req, &NeverCancelled).await {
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

struct CompatibleProbeSpec<'a> {
    provider: &'static str,
    connected_prefix: &'static str,
    missing_key_message: &'static str,
    secret_key: SecretKey,
    raw_base_url: Option<&'a str>,
    default_endpoint: &'static str,
    normalize_fn: fn(&str) -> String,
}

fn redact_message(raw: &str) -> String {
    let redactor = Redactor::new();
    let (clean, _) = redactor.redact_text(raw);
    clean
}

fn build_tiny_probe_request(provider: &str, model: Option<String>) -> AiCompletionRequest {
    AiCompletionRequest {
        request_id: format!("probe-{provider}"),
        model: model.filter(|m| !m.trim().is_empty()),
        system_prompt: "Reply with OK.".to_string(),
        user_prompt: "ping".to_string(),
        max_output_tokens: 16,
        temperature_tenths: 0,
        expect_json: false,
        image_attachments: Vec::new(),
        reasoning_effort: None,
    }
}

fn cloud_probe_http_cfg() -> AiHttpConfig {
    AiHttpConfig {
        connect_timeout: Duration::from_secs(5),
        total_timeout: Duration::from_secs(CLOUD_PROBE_TIMEOUT_SECS),
        max_retries: 0,
        max_response_bytes: PROBE_MAX_RESPONSE_BYTES,
        ..AiHttpConfig::default()
    }
}

fn derive_ollama_tags_url(ollama_endpoint: Option<&str>) -> String {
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

async fn probe_compatible_provider(
    ctx: &ProbeContext,
    spec: CompatibleProbeSpec<'_>,
) -> Result<AiProbeResult, PortError> {
    let candidate_url = match spec.raw_base_url.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => (spec.normalize_fn)(raw),
        None => spec.default_endpoint.to_string(),
    };
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(OutboundNetPolicy::for_openai_compatible);
    if let Err(err) = policy.validate_url(&candidate_url) {
        return Ok(ctx.result(
            spec.provider,
            false,
            "invalid_url",
            redact_message(&err.to_string()),
        ));
    }
    if let Some(missing) = ctx
        .check_key(spec.secret_key, spec.provider, spec.missing_key_message)
        .await?
    {
        return Ok(missing);
    }
    if let Err(err) = validate_url_with_dns_async(&policy, &candidate_url).await {
        return Ok(ctx.classify_error(spec.provider, &err));
    }

    let cfg = cloud_probe_http_cfg();
    let store = Arc::clone(&ctx.secret_store);
    let built: Result<Box<dyn AiProviderPort>, PortError> =
        if spec.provider == "anthropic_compatible" {
            AnthropicCompatibleAdapter::new_with_policy(
                store,
                Some(candidate_url),
                ctx.model.clone(),
                cfg,
                policy,
            )
            .map(|a| Box::new(a) as Box<dyn AiProviderPort>)
        } else {
            OpenAiCompatibleAdapter::new_with_policy(
                store,
                Some(candidate_url),
                ctx.model.clone(),
                cfg,
                policy,
            )
            .map(|a| Box::new(a) as Box<dyn AiProviderPort>)
        };
    let adapter = match built {
        Ok(a) => a,
        Err(err) => return Ok(ctx.classify_error(spec.provider, &err)),
    };
    Ok(ctx
        .run_adapter(spec.provider, spec.connected_prefix, adapter.as_ref())
        .await)
}

async fn probe_ollama(
    ctx: &ProbeContext,
    ollama_endpoint: Option<&str>,
) -> Result<AiProbeResult, PortError> {
    let tags_url = derive_ollama_tags_url(ollama_endpoint);
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(OutboundNetPolicy::for_local_ollama);
    if let Err(err) = validate_url_with_dns_async(&policy, &tags_url).await {
        return Ok(ctx.classify_error("ollama", &err));
    }
    let cfg = AiHttpConfig {
        connect_timeout: Duration::from_secs(OLLAMA_PROBE_TIMEOUT_SECS),
        total_timeout: Duration::from_secs(OLLAMA_PROBE_TIMEOUT_SECS),
        max_retries: 0,
        max_response_bytes: PROBE_MAX_RESPONSE_BYTES,
        ..AiHttpConfig::default()
    };
    let client = build_http_client(&cfg)?;
    match get_bounded(
        "ollama",
        &client,
        &policy,
        &cfg,
        &tags_url,
        HeaderMap::new(),
        &NeverCancelled,
    )
    .await
    {
        Ok(body) => {
            let count = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v.get("models").and_then(|m| m.as_array()).map(Vec::len));
            let msg = match count {
                Some(n) => format!("Connected to local Ollama ({n} model(s) available)."),
                None => "Connected to local Ollama server.".to_string(),
            };
            Ok(ctx.result("ollama", true, "connected", msg))
        }
        Err(err) => Ok(ctx.classify_error("ollama", &err)),
    }
}

async fn probe_openai(ctx: &ProbeContext) -> Result<AiProbeResult, PortError> {
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(OutboundNetPolicy::cloud_ai_default);
    if let Err(err) = policy.validate_url(DEFAULT_OPENAI_ENDPOINT) {
        return Ok(ctx.result(
            "openai",
            false,
            "invalid_url",
            redact_message(&err.to_string()),
        ));
    }
    if let Some(missing) = ctx
        .check_key(
            SecretKey::openai_api_key(),
            "openai",
            "OpenAI API key is not configured.",
        )
        .await?
    {
        return Ok(missing);
    }
    let adapter = OpenAiAdapter::new(
        Arc::clone(&ctx.secret_store),
        ctx.model.clone(),
        cloud_probe_http_cfg(),
    )?
    .with_policy(policy);
    Ok(ctx
        .run_adapter("openai", "Connected to OpenAI", &adapter)
        .await)
}

async fn probe_gemini(ctx: &ProbeContext) -> Result<AiProbeResult, PortError> {
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(OutboundNetPolicy::cloud_ai_default);
    let probe_url =
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent";
    if let Err(err) = policy.validate_url(probe_url) {
        return Ok(ctx.result(
            "gemini",
            false,
            "invalid_url",
            redact_message(&err.to_string()),
        ));
    }
    if let Some(missing) = ctx
        .check_key(
            SecretKey::gemini_api_key(),
            "gemini",
            "Gemini API key is not configured.",
        )
        .await?
    {
        return Ok(missing);
    }
    let adapter = match GeminiAdapter::new(
        Arc::clone(&ctx.secret_store),
        ctx.model.clone(),
        cloud_probe_http_cfg(),
    ) {
        Ok(a) => a.with_policy(policy),
        Err(err) => return Ok(ctx.classify_error("gemini", &err)),
    };
    Ok(ctx
        .run_adapter("gemini", "Connected to Gemini", &adapter)
        .await)
}

async fn probe_bedrock(
    ctx: &ProbeContext,
    aws_region: Option<String>,
) -> Result<AiProbeResult, PortError> {
    let region = aws_region
        .or_else(|| std::env::var("AWS_REGION").ok())
        .unwrap_or_else(|| "us-east-1".to_string());
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(OutboundNetPolicy::for_aws_live);
    let probe_url = format!("https://bedrock-runtime.{region}.amazonaws.com/");
    if let Err(err) = policy.validate_url(&probe_url) {
        return Ok(ctx.result(
            "bedrock",
            false,
            "invalid_url",
            redact_message(&err.to_string()),
        ));
    }
    if let Some(missing) = ctx
        .check_key(
            SecretKey::bedrock_api_key(),
            "bedrock",
            "AWS Bedrock API key/credentials are not configured.",
        )
        .await?
    {
        return Ok(missing);
    }
    #[cfg(feature = "bedrock")]
    {
        let adapter = crate::ai::BedrockAdapter::new(
            region,
            ctx.model.clone(),
            Arc::clone(&ctx.secret_store),
        )
        .with_net_policy(policy);
        Ok(ctx
            .run_adapter("bedrock", "Connected to AWS Bedrock", &adapter)
            .await)
    }
    #[cfg(not(feature = "bedrock"))]
    {
        Ok(ctx.result(
            "bedrock",
            false,
            "unreachable",
            "AWS Bedrock adapter feature is disabled in this build.",
        ))
    }
}

/// Runs a bounded connectivity test for the given AI provider without mutating any state.
pub async fn probe_ai_provider(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    openai_compatible_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
) -> Result<AiProbeResult, PortError> {
    probe_ai_provider_with_policy(
        provider,
        model,
        ollama_endpoint,
        openai_compatible_base_url,
        aws_region,
        secret_store,
        None,
    )
    .await
}

/// Runs a bounded connectivity test with an optional explicit `OutboundNetPolicy` override
/// (e.g., `OutboundNetPolicy::for_loopback_test(port)` for offline loopback contract tests).
pub async fn probe_ai_provider_with_policy(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    openai_compatible_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
    policy_override: Option<OutboundNetPolicy>,
) -> Result<AiProbeResult, PortError> {
    let ctx = ProbeContext {
        model,
        secret_store,
        policy_override,
        started: Instant::now(),
    };
    match provider.trim().to_ascii_lowercase().as_str() {
        "mock" => Ok(ctx.result(
            "mock",
            true,
            "connected",
            "Offline deterministic mock provider is ready.",
        )),
        "ollama" => probe_ollama(&ctx, ollama_endpoint.as_deref()).await,
        "openai" => probe_openai(&ctx).await,
        "gemini" => probe_gemini(&ctx).await,
        "openai_compatible" => {
            probe_compatible_provider(
                &ctx,
                CompatibleProbeSpec {
                    provider: "openai_compatible",
                    connected_prefix: "Connected to OpenAI-compatible endpoint",
                    missing_key_message: "OpenAI-compatible API key is not configured.",
                    secret_key: SecretKey::openai_compatible_api_key(),
                    raw_base_url: openai_compatible_base_url.as_deref(),
                    default_endpoint: DEFAULT_OPENAI_COMPATIBLE_ENDPOINT,
                    normalize_fn: normalize_openai_compatible_endpoint,
                },
            )
            .await
        }
        "anthropic_compatible" => {
            probe_compatible_provider(
                &ctx,
                CompatibleProbeSpec {
                    provider: "anthropic_compatible",
                    connected_prefix: "Connected to Anthropic-compatible endpoint",
                    missing_key_message: "Anthropic-compatible API key is not configured.",
                    secret_key: SecretKey::anthropic_compatible_api_key(),
                    raw_base_url: openai_compatible_base_url.as_deref(),
                    default_endpoint: DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT,
                    normalize_fn: normalize_anthropic_endpoint,
                },
            )
            .await
        }
        "bedrock" => probe_bedrock(&ctx, aws_region).await,
        other => Err(PortError::not_supported(format!(
            "unsupported AI provider '{other}'; expected mock | ollama | openai | gemini | bedrock | openai_compatible | anthropic_compatible"
        ))),
    }
}

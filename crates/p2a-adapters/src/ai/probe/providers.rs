use std::sync::Arc;
use std::time::Duration;

use p2a_ports::{AiProviderPort, PortError, SecretKey};
use p2a_security::OutboundNetPolicy;
use reqwest::header::HeaderMap;

use crate::ai::anthropic_compatible::AnthropicCompatibleAdapter;
use crate::ai::gemini::GeminiAdapter;
use crate::ai::http_transport::{
    build_http_client, get_bounded, validate_url_with_dns_async, AiHttpConfig,
};
use crate::ai::openai::{OpenAiAdapter, DEFAULT_OPENAI_ENDPOINT};
use crate::ai::openai_compatible::OpenAiCompatibleAdapter;

use super::classify::{
    cloud_probe_http_cfg, derive_ollama_tags_url, redact_message, CompatibleProbeSpec,
    ProbeContext, OLLAMA_PROBE_TIMEOUT_SECS, PROBE_MAX_RESPONSE_BYTES,
};
use super::AiProbeResult;

pub(super) async fn probe_compatible_provider(
    ctx: &ProbeContext<'_>,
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

pub(super) async fn probe_ollama(
    ctx: &ProbeContext<'_>,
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
        ctx.cancel,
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

pub(super) async fn probe_openai(ctx: &ProbeContext<'_>) -> Result<AiProbeResult, PortError> {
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

pub(super) async fn probe_gemini(ctx: &ProbeContext<'_>) -> Result<AiProbeResult, PortError> {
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

pub(super) async fn probe_bedrock(
    ctx: &ProbeContext<'_>,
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
    #[cfg(feature = "bedrock")]
    {
        let adapter = crate::ai::BedrockAdapter::new(
            region,
            ctx.model.clone(),
            Arc::clone(&ctx.secret_store),
        )
        .with_net_policy(policy)
        .with_http_config(cloud_probe_http_cfg());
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

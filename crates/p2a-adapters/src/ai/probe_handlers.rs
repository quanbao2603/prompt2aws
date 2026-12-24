//! Built-in AI provider connectivity probe handlers and probe HTTP configuration.

use std::sync::Arc;
use std::time::Duration;

use p2a_ports::{PortError, SecretKey};
use reqwest::header::HeaderMap;

use super::registry::{
    AiFactoryBuildArgs, AiProbeOptions, AiProbeResult, AiProviderDescriptor, ProbeContext,
};
use crate::shared::http_transport::{get_bounded, validate_url_with_dns_async, AiHttpConfig};

pub const OLLAMA_PROBE_TIMEOUT_SECS: u64 = 3;
pub const CLOUD_PROBE_TIMEOUT_SECS: u64 = 60;
pub const CLOUD_PROBE_MAX_RETRIES: u8 = 2;
pub const CLOUD_PROBE_OVERALL_DEADLINE_SECS: u64 = 195;
pub(super) const PROBE_MAX_RESPONSE_BYTES: usize = 256 * 1024;
pub(super) const DEFAULT_OLLAMA_TAGS_URL: &str = "http://127.0.0.1:11434/api/tags";

pub(crate) fn redact_message(raw: &str) -> String {
    let redactor = p2a_security::Redactor::new();
    let (clean, _) = redactor.redact_text(raw);
    clean
}

pub fn cloud_probe_http_cfg() -> AiHttpConfig {
    AiHttpConfig {
        connect_timeout: Duration::from_secs(10),
        total_timeout: Duration::from_secs(CLOUD_PROBE_TIMEOUT_SECS),
        overall_deadline: Duration::from_secs(CLOUD_PROBE_OVERALL_DEADLINE_SECS),
        max_retries: CLOUD_PROBE_MAX_RETRIES,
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

pub(crate) async fn probe_mock_descriptor(
    ctx: &ProbeContext<'_>,
    desc: &AiProviderDescriptor,
) -> Result<AiProbeResult, PortError> {
    Ok(ctx.result(
        desc.id,
        true,
        "connected",
        "Offline deterministic mock provider is ready.",
    ))
}

pub(crate) async fn probe_compatible_descriptor(
    ctx: &ProbeContext<'_>,
    opts: &AiProbeOptions<'_>,
    desc: &AiProviderDescriptor,
) -> Result<AiProbeResult, PortError> {
    let raw_base_url = opts
        .openai_compatible_base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let candidate_url = match (raw_base_url, desc.normalize_endpoint) {
        (Some(raw), Some(norm_fn)) => norm_fn(raw),
        (Some(raw), None) => raw.to_string(),
        (None, _) => desc.default_endpoint.unwrap_or_default().to_string(),
    };
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(desc.default_net_policy);
    if let Err(err) = policy.validate_url(&candidate_url) {
        return Ok(ctx.result(
            desc.id,
            false,
            "invalid_url",
            redact_message(&err.to_string()),
        ));
    }
    if let Some(secret_name) = desc.api_key_secret_name {
        let missing_msg = format!("{} API key is not configured.", desc.display_name);
        if let Some(missing) = ctx
            .check_key(
                SecretKey::provider_api_key(secret_name),
                desc.id,
                &missing_msg,
            )
            .await?
        {
            return Ok(missing);
        }
    }
    if let Err(err) = validate_url_with_dns_async(&policy, &candidate_url).await {
        return Ok(ctx.classify_error(desc.id, &err));
    }

    let built = (desc.factory)(&AiFactoryBuildArgs {
        model: ctx.model.clone(),
        endpoint_override: Some(candidate_url),
        aws_region: opts.aws_region.clone(),
        secret_store: Arc::clone(&ctx.secret_store),
        http_cfg: cloud_probe_http_cfg(),
        policy_override: Some(policy),
    });
    let adapter = match built {
        Ok(a) => a,
        Err(err) => return Ok(ctx.classify_error(desc.id, &err)),
    };
    let connected_prefix = format!("Connected to {} endpoint", desc.display_name);
    Ok(ctx
        .run_adapter(desc.id, &connected_prefix, adapter.as_ref())
        .await)
}

pub(crate) async fn probe_ollama_descriptor(
    ctx: &ProbeContext<'_>,
    ollama_endpoint: Option<&str>,
) -> Result<AiProbeResult, PortError> {
    let tags_url = derive_ollama_tags_url(ollama_endpoint);
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(p2a_security::OutboundNetPolicy::for_local_ollama);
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
    match get_bounded(
        "ollama",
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

pub(crate) async fn probe_cloud_api_descriptor(
    ctx: &ProbeContext<'_>,
    opts: &AiProbeOptions<'_>,
    desc: &AiProviderDescriptor,
) -> Result<AiProbeResult, PortError> {
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(desc.default_net_policy);
    if let Some(endpoint) = desc.default_endpoint {
        if let Err(err) = policy.validate_url(endpoint) {
            return Ok(ctx.result(
                desc.id,
                false,
                "invalid_url",
                redact_message(&err.to_string()),
            ));
        }
    }
    if let Some(secret_name) = desc.api_key_secret_name {
        let missing_msg = format!("{} API key is not configured.", desc.display_name);
        if let Some(missing) = ctx
            .check_key(
                SecretKey::provider_api_key(secret_name),
                desc.id,
                &missing_msg,
            )
            .await?
        {
            return Ok(missing);
        }
    }
    let built = (desc.factory)(&AiFactoryBuildArgs {
        model: ctx.model.clone(),
        endpoint_override: None,
        aws_region: opts.aws_region.clone(),
        secret_store: Arc::clone(&ctx.secret_store),
        http_cfg: cloud_probe_http_cfg(),
        policy_override: Some(policy),
    });
    let adapter = match built {
        Ok(a) => a,
        Err(err) => return Ok(ctx.classify_error(desc.id, &err)),
    };
    let connected_prefix = format!("Connected to {}", desc.display_name);
    Ok(ctx
        .run_adapter(desc.id, &connected_prefix, adapter.as_ref())
        .await)
}

pub(crate) async fn probe_bedrock_descriptor(
    ctx: &ProbeContext<'_>,
    desc: &AiProviderDescriptor,
    aws_region: Option<String>,
) -> Result<AiProbeResult, PortError> {
    let region = aws_region
        .clone()
        .or_else(|| std::env::var("AWS_REGION").ok())
        .unwrap_or_else(|| "us-east-1".to_string());
    let policy = ctx
        .policy_override
        .clone()
        .unwrap_or_else(desc.default_net_policy);
    let probe_url = format!("https://bedrock-runtime.{region}.amazonaws.com/");
    if let Err(err) = policy.validate_url(&probe_url) {
        return Ok(ctx.result(
            desc.id,
            false,
            "invalid_url",
            redact_message(&err.to_string()),
        ));
    }
    #[cfg(feature = "bedrock")]
    {
        let built = (desc.factory)(&AiFactoryBuildArgs {
            model: ctx.model.clone(),
            endpoint_override: None,
            aws_region: Some(region),
            secret_store: Arc::clone(&ctx.secret_store),
            http_cfg: cloud_probe_http_cfg(),
            policy_override: Some(policy),
        });
        let adapter = match built {
            Ok(a) => a,
            Err(err) => return Ok(ctx.classify_error(desc.id, &err)),
        };
        Ok(ctx
            .run_adapter(desc.id, "Connected to AWS Bedrock", adapter.as_ref())
            .await)
    }
    #[cfg(not(feature = "bedrock"))]
    {
        Ok(ctx.result(
            desc.id,
            false,
            "unreachable",
            "AWS Bedrock adapter feature is disabled in this build.",
        ))
    }
}

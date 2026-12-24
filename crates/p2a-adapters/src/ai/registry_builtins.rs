//! Built-in AI provider descriptor registrations and factory/probe adapters (`S3-4`).

use std::sync::{Arc, OnceLock};

use p2a_ports::{
    find_builtin_ai_provider, AiProviderCapabilities, AiProviderPort, BoxFuture, PortError,
};
use p2a_security::OutboundNetPolicy;

use super::anthropic_compatible::{
    normalize_anthropic_endpoint, AnthropicCompatibleAdapter, DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT,
};
use super::gemini::GeminiAdapter;
use super::mock::MockAiAdapter;
use super::ollama::OllamaAdapter;
use super::openai::OpenAiAdapter;
use super::openai_compatible::{
    normalize_openai_compatible_endpoint, OpenAiCompatibleAdapter,
    DEFAULT_OPENAI_COMPATIBLE_ENDPOINT,
};
use super::probe_handlers::{
    probe_bedrock_descriptor, probe_cloud_api_descriptor, probe_compatible_descriptor,
    probe_mock_descriptor, probe_ollama_descriptor,
};
use super::registry::{
    AiFactoryBuildArgs, AiProbeOptions, AiProbeResult, AiProviderDescriptor, AiProviderFactoryFn,
    AiProviderProbeFn, AiProviderRegistry, ProbeContext,
};

/// Returns the shared process-wide registry seeded with all 7 built-in providers.
pub(crate) fn default_ai_provider_registry() -> &'static AiProviderRegistry {
    static REGISTRY: OnceLock<AiProviderRegistry> = OnceLock::new();
    REGISTRY.get_or_init(build_builtin_ai_provider_registry)
}

/// Constructs a fresh registry pre-populated with all 7 built-in AI providers.
pub(crate) fn build_builtin_ai_provider_registry() -> AiProviderRegistry {
    let mut reg = AiProviderRegistry::empty();
    register_builtin_providers(&mut reg);
    reg
}

fn register_builtin_providers(reg: &mut AiProviderRegistry) {
    reg.register(builtin_descriptor(
        "mock",
        "Mock",
        None,
        OutboundNetPolicy::for_local_ollama,
        build_mock_adapter,
        probe_mock_fn,
    ));
    reg.register_alias("", "mock");

    reg.register(builtin_descriptor(
        "openai",
        "OpenAI",
        None,
        OutboundNetPolicy::cloud_ai_default,
        build_openai_adapter,
        probe_openai_fn,
    ));
    reg.register(builtin_descriptor(
        "gemini",
        "Gemini",
        None,
        OutboundNetPolicy::cloud_ai_default,
        build_gemini_adapter,
        probe_gemini_fn,
    ));
    reg.register(builtin_descriptor(
        "ollama",
        "Ollama",
        None,
        OutboundNetPolicy::for_local_ollama,
        build_ollama_adapter,
        probe_ollama_fn,
    ));
    reg.register(builtin_descriptor(
        "openai_compatible",
        "OpenAI-compatible",
        Some(normalize_openai_compatible_endpoint),
        OutboundNetPolicy::for_openai_compatible,
        build_openai_compatible_adapter,
        probe_compatible_fn,
    ));
    reg.register(builtin_descriptor(
        "anthropic_compatible",
        "Anthropic-compatible",
        Some(normalize_anthropic_endpoint),
        OutboundNetPolicy::for_openai_compatible,
        build_anthropic_compatible_adapter,
        probe_compatible_fn,
    ));
    reg.register(builtin_descriptor(
        "bedrock",
        "AWS Bedrock",
        None,
        OutboundNetPolicy::for_aws_live,
        build_bedrock_adapter,
        probe_bedrock_fn,
    ));
}

fn builtin_descriptor(
    id: &'static str,
    display_name: &'static str,
    normalize_endpoint: Option<fn(&str) -> String>,
    default_net_policy: fn() -> OutboundNetPolicy,
    factory: AiProviderFactoryFn,
    probe: AiProviderProbeFn,
) -> AiProviderDescriptor {
    if let Some(meta) = find_builtin_ai_provider(id) {
        return AiProviderDescriptor {
            id: meta.id,
            protocol: meta.protocol,
            display_name,
            default_endpoint: meta.default_endpoint,
            default_capabilities: meta
                .default_capabilities
                .to_capabilities(meta.id, meta.default_model),
            supports_custom_endpoint: meta.supports_custom_endpoint,
            api_key_secret_name: meta.api_key_secret_name,
            normalize_endpoint,
            default_net_policy,
            factory,
            probe,
        };
    }
    AiProviderDescriptor {
        id,
        protocol: id,
        display_name,
        default_endpoint: None,
        default_capabilities: AiProviderCapabilities {
            provider_id: id.to_string(),
            model_id: String::new(),
            supports_structured_json: false,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 0,
            max_output_tokens: 0,
            network_state: p2a_ports::NetworkState::LocalOnly,
            data_residency: "unknown".to_string(),
        },
        supports_custom_endpoint: false,
        api_key_secret_name: None,
        normalize_endpoint,
        default_net_policy,
        factory,
        probe,
    }
}

fn build_mock_adapter(_args: &AiFactoryBuildArgs) -> Result<Box<dyn AiProviderPort>, PortError> {
    Ok(Box::new(MockAiAdapter::deterministic_offline()))
}

fn build_openai_adapter(args: &AiFactoryBuildArgs) -> Result<Box<dyn AiProviderPort>, PortError> {
    let adapter = OpenAiAdapter::new(
        Arc::clone(&args.secret_store),
        args.model.clone(),
        args.http_cfg.clone(),
    )?;
    let adapter = match args.policy_override.clone() {
        Some(policy) => adapter.with_policy(policy),
        None => adapter,
    };
    Ok(Box::new(adapter))
}

fn build_gemini_adapter(args: &AiFactoryBuildArgs) -> Result<Box<dyn AiProviderPort>, PortError> {
    let adapter = GeminiAdapter::new(
        Arc::clone(&args.secret_store),
        args.model.clone(),
        args.http_cfg.clone(),
    )?;
    let adapter = match args.policy_override.clone() {
        Some(policy) => adapter.with_policy(policy),
        None => adapter,
    };
    Ok(Box::new(adapter))
}

fn build_ollama_adapter(args: &AiFactoryBuildArgs) -> Result<Box<dyn AiProviderPort>, PortError> {
    match args.policy_override.clone() {
        Some(policy) => Ok(Box::new(OllamaAdapter::new_with_policy(
            args.endpoint_override.clone(),
            args.model.clone(),
            args.http_cfg.clone(),
            policy,
        )?)),
        None => Ok(Box::new(OllamaAdapter::new(
            args.endpoint_override.clone(),
            args.model.clone(),
            args.http_cfg.clone(),
        )?)),
    }
}

fn build_openai_compatible_adapter(
    args: &AiFactoryBuildArgs,
) -> Result<Box<dyn AiProviderPort>, PortError> {
    let endpoint = Some(
        args.endpoint_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_openai_compatible_endpoint)
            .unwrap_or_else(|| DEFAULT_OPENAI_COMPATIBLE_ENDPOINT.to_string()),
    );
    match args.policy_override.clone() {
        Some(policy) => Ok(Box::new(OpenAiCompatibleAdapter::new_with_policy(
            Arc::clone(&args.secret_store),
            endpoint,
            args.model.clone(),
            args.http_cfg.clone(),
            policy,
        )?)),
        None => Ok(Box::new(OpenAiCompatibleAdapter::new(
            Arc::clone(&args.secret_store),
            args.endpoint_override.clone(),
            args.model.clone(),
            args.http_cfg.clone(),
        )?)),
    }
}

fn build_anthropic_compatible_adapter(
    args: &AiFactoryBuildArgs,
) -> Result<Box<dyn AiProviderPort>, PortError> {
    let endpoint = Some(
        args.endpoint_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_anthropic_endpoint)
            .unwrap_or_else(|| DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT.to_string()),
    );
    match args.policy_override.clone() {
        Some(policy) => Ok(Box::new(AnthropicCompatibleAdapter::new_with_policy(
            Arc::clone(&args.secret_store),
            endpoint,
            args.model.clone(),
            args.http_cfg.clone(),
            policy,
        )?)),
        None => Ok(Box::new(AnthropicCompatibleAdapter::new(
            Arc::clone(&args.secret_store),
            args.endpoint_override.clone(),
            args.model.clone(),
            args.http_cfg.clone(),
        )?)),
    }
}

fn build_bedrock_adapter(args: &AiFactoryBuildArgs) -> Result<Box<dyn AiProviderPort>, PortError> {
    #[cfg(feature = "bedrock")]
    {
        let region = args
            .aws_region
            .clone()
            .or_else(|| std::env::var("AWS_REGION").ok())
            .unwrap_or_else(|| "us-east-1".to_string());
        let adapter = crate::ai::bedrock::BedrockAdapter::new(
            region,
            args.model.clone(),
            Arc::clone(&args.secret_store),
        )?
        .with_http_config(args.http_cfg.clone());
        let adapter = match args.policy_override.clone() {
            Some(policy) => adapter.with_net_policy(policy),
            None => adapter,
        };
        Ok(Box::new(adapter))
    }
    #[cfg(not(feature = "bedrock"))]
    {
        let _ = args;
        Err(PortError::not_supported(
            "AWS Bedrock adapter feature is disabled in this build",
        ))
    }
}

fn probe_mock_fn<'a>(
    desc: &'a AiProviderDescriptor,
    ctx: &'a ProbeContext<'a>,
    _opts: &'a AiProbeOptions<'a>,
) -> BoxFuture<'a, Result<AiProbeResult, PortError>> {
    Box::pin(async move { probe_mock_descriptor(ctx, desc).await })
}

fn probe_openai_fn<'a>(
    desc: &'a AiProviderDescriptor,
    ctx: &'a ProbeContext<'a>,
    opts: &'a AiProbeOptions<'a>,
) -> BoxFuture<'a, Result<AiProbeResult, PortError>> {
    Box::pin(async move { probe_cloud_api_descriptor(ctx, opts, desc).await })
}

fn probe_gemini_fn<'a>(
    desc: &'a AiProviderDescriptor,
    ctx: &'a ProbeContext<'a>,
    opts: &'a AiProbeOptions<'a>,
) -> BoxFuture<'a, Result<AiProbeResult, PortError>> {
    Box::pin(async move { probe_cloud_api_descriptor(ctx, opts, desc).await })
}

fn probe_ollama_fn<'a>(
    _desc: &'a AiProviderDescriptor,
    ctx: &'a ProbeContext<'a>,
    opts: &'a AiProbeOptions<'a>,
) -> BoxFuture<'a, Result<AiProbeResult, PortError>> {
    Box::pin(async move { probe_ollama_descriptor(ctx, opts.ollama_endpoint.as_deref()).await })
}

fn probe_compatible_fn<'a>(
    desc: &'a AiProviderDescriptor,
    ctx: &'a ProbeContext<'a>,
    opts: &'a AiProbeOptions<'a>,
) -> BoxFuture<'a, Result<AiProbeResult, PortError>> {
    Box::pin(async move { probe_compatible_descriptor(ctx, opts, desc).await })
}

fn probe_bedrock_fn<'a>(
    desc: &'a AiProviderDescriptor,
    ctx: &'a ProbeContext<'a>,
    opts: &'a AiProbeOptions<'a>,
) -> BoxFuture<'a, Result<AiProbeResult, PortError>> {
    Box::pin(async move { probe_bedrock_descriptor(ctx, desc, opts.aws_region.clone()).await })
}

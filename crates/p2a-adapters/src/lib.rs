//! Outbound provider adapters implementing `p2a-ports` traits (`AGENTS.md` §3.2 & §4).
//!
//! Adapters contain zero domain/AWS business logic: they translate port DTOs to provider
//! wire formats, enforce SSRF/timeout/size-limit/retryability contracts, and redact secrets.

pub mod ai;
pub mod cloud;
pub mod iac_sandbox;

pub use ai::{
    classify_http_status, AiHttpConfig, GeminiAdapter, MockAiAdapter, OllamaAdapter, OpenAiAdapter,
    DEFAULT_CONNECT_TIMEOUT_SECS, DEFAULT_MAX_RETRIES, DEFAULT_TOTAL_TIMEOUT_SECS,
    MAX_PROVIDER_RESPONSE_BYTES,
};
pub use cloud::{
    aws_live_capabilities, ministack_capabilities, MiniStackDiscoveryAdapter,
    MockCloudDiscoveryAdapter, MockCloudLogsAdapter,
};
pub use iac_sandbox::SandboxedIacCliValidator;

#[cfg(feature = "aws-live")]
pub use cloud::{
    resolve_aws_credentials, AwsCredentials, AwsLiveConfig, AwsLiveDiscoveryAdapter,
    AwsLiveLogsAdapter, AwsOnlinePricingAdapter,
};

#[cfg(feature = "bedrock")]
pub use ai::BedrockAdapter;

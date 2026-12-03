//! Composition root bridge for `prompt2aws-cli` (`AGENTS.md` §16.0 & Refactor R2).
//!
//! Delegates all concrete outbound adapter instantiation to `p2a-infrastructure`
//! so `prompt2aws-cli` never depends directly on `p2a-adapters`.

use p2a_infrastructure::{
    build_ai_provider_with_options, build_cloud_discovery_by_target_with_profile,
    build_default_secret_store,
};
use p2a_ports::{AiProviderPort, CloudDiscoveryPort, PortError};

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum AiProviderArg {
    Openai,
    Gemini,
    Ollama,
    Bedrock,
    Mock,
}

impl AiProviderArg {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Gemini => "gemini",
            Self::Ollama => "ollama",
            Self::Bedrock => "bedrock",
            Self::Mock => "mock",
        }
    }
}

/// Constructs the requested `AiProviderPort` via `p2a-infrastructure` using OS Keyring -> Env layering.
pub fn build_ai_provider(
    provider: AiProviderArg,
    model: Option<String>,
    ollama_endpoint: Option<String>,
) -> Result<Box<dyn AiProviderPort>, PortError> {
    let secrets = build_default_secret_store();
    build_ai_provider_with_options(provider.as_str(), model, ollama_endpoint, None, secrets)
}

/// Constructs the requested `CloudDiscoveryPort` via `p2a-infrastructure`.
pub fn build_cloud_discovery(
    target: &str,
    region: &str,
    profile: Option<String>,
) -> Result<Box<dyn CloudDiscoveryPort>, PortError> {
    build_cloud_discovery_by_target_with_profile(target, region, profile, None)
}

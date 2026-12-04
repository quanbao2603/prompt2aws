//! Shared composition root wiring `SqliteRepository`, `CatalogRegistry`, `SecretStore`, and AI adapters.

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use p2a_adapters::ai::{
    normalize_anthropic_endpoint, normalize_openai_compatible_endpoint, AiProbeResult,
};
use p2a_adapters::ai::{probe_ai_provider, AnthropicCompatibleAdapter, OpenAiCompatibleAdapter};
use p2a_adapters::{
    AiHttpConfig, BedrockAdapter, GeminiAdapter, MiniStackDiscoveryAdapter, MockAiAdapter,
    MockCloudDiscoveryAdapter, OllamaAdapter, OpenAiAdapter,
};
use p2a_catalog::CatalogRegistry;
use p2a_persistence::{PersistenceError, SqliteRepository, WorkspaceProjectStore};
use p2a_ports::{
    AiProviderPort, CloudDiscoveryPort, DefaultApprovalPolicy, PortError, SecretStore,
};
use p2a_security::{
    ApprovalTokenGuard, EnvSecretStore, KeyringSecretStore, LayeredSecretStore, SecretString,
};
use thiserror::Error;

use crate::config::P2aConfig;
use crate::icon_sync::{default_icon_cache_dir, load_catalog_from_dir, GENERATED_CATALOG_FILENAME};

#[derive(Debug, Error)]
pub enum InfraError {
    #[error("persistence initialization failed: {0}")]
    Persistence(#[from] PersistenceError),

    #[error("catalog initialization failed: {0}")]
    Catalog(String),

    #[error("port error: {0}")]
    Port(#[from] PortError),
}

/// Shared runtime dependency container constructed at binary composition roots.
pub struct RuntimeWiring {
    pub config: P2aConfig,
    pub repo: Arc<SqliteRepository>,
    pub workspace_fs: WorkspaceProjectStore,
    pub catalog: Arc<CatalogRegistry>,
    pub catalog_root: Option<PathBuf>,
    pub secret_store: Arc<dyn SecretStore>,
    pub policy: DefaultApprovalPolicy,
    pub token_guard: Arc<ApprovalTokenGuard>,
}

impl std::fmt::Debug for RuntimeWiring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeWiring")
            .field("config", &self.config)
            .field("catalog_root", &self.catalog_root)
            .finish()
    }
}

/// Builds the default production `SecretStore` layering OS Keyring -> Environment Variables.
pub fn build_default_secret_store() -> Arc<dyn SecretStore> {
    Arc::new(LayeredSecretStore::new(vec![
        Box::new(KeyringSecretStore::new()),
        Box::new(EnvSecretStore::default()),
    ]))
}

impl RuntimeWiring {
    pub fn initialize(config: P2aConfig) -> Result<Self, InfraError> {
        let repo = Arc::new(SqliteRepository::open(&config.db_path)?);
        let workspace_fs = WorkspaceProjectStore::new(&config.workspace_dir)?;
        let (catalog, catalog_root) = load_catalog(config.catalog_dir.as_deref())?;
        let secret_store: Arc<dyn SecretStore> = build_default_secret_store();
        let token_guard = Arc::new(ApprovalTokenGuard::new(SecretString::new(format!(
            "p2a-session-signing-key-{}",
            std::process::id()
        ))));
        Ok(Self {
            config,
            repo,
            workspace_fs,
            catalog: Arc::new(catalog),
            catalog_root,
            secret_store,
            policy: DefaultApprovalPolicy,
            token_guard,
        })
    }

    pub fn initialize_in_memory(workspace_dir: &Path) -> Result<Self, InfraError> {
        let repo = Arc::new(SqliteRepository::open_in_memory()?);
        let workspace_fs = WorkspaceProjectStore::new(workspace_dir)?;
        let catalog =
            CatalogRegistry::from_embedded().map_err(|e| InfraError::Catalog(e.to_string()))?;
        let config = P2aConfig {
            workspace_dir: workspace_dir.to_path_buf(),
            ..Default::default()
        };
        let token_guard = Arc::new(ApprovalTokenGuard::new(SecretString::new(format!(
            "p2a-inmem-signing-key-{}",
            std::process::id()
        ))));
        Ok(Self {
            config,
            repo,
            workspace_fs,
            catalog: Arc::new(catalog),
            catalog_root: None,
            secret_store: Arc::new(EnvSecretStore::default()),
            policy: DefaultApprovalPolicy,
            token_guard,
        })
    }
}

fn load_catalog(
    explicit_dir: Option<&Path>,
) -> Result<(CatalogRegistry, Option<PathBuf>), InfraError> {
    if let Some(dir) = explicit_dir {
        if dir.join(GENERATED_CATALOG_FILENAME).is_file() {
            let reg = load_catalog_from_dir(dir).map_err(InfraError::Catalog)?;
            return Ok((reg, Some(dir.to_path_buf())));
        }
    }
    if let Some(cache_dir) = default_icon_cache_dir() {
        if cache_dir.join(GENERATED_CATALOG_FILENAME).is_file() {
            if let Ok(reg) = load_catalog_from_dir(&cache_dir) {
                return Ok((reg, Some(cache_dir)));
            }
        }
    }
    let embedded =
        CatalogRegistry::from_embedded().map_err(|e| InfraError::Catalog(e.to_string()))?;
    Ok((embedded, None))
}

/// Factory constructing a configured `AiProviderPort` from a provider identifier string.
pub fn build_ai_provider_by_name(
    provider: &str,
    model: Option<String>,
    secret_store: Arc<dyn SecretStore>,
) -> Result<Box<dyn AiProviderPort>, PortError> {
    build_ai_provider_with_options(provider, model, None, None, secret_store)
}

/// Full composition factory for `AiProviderPort`, wiring concrete outbound adapters
/// exclusively inside `p2a-infrastructure` (`AGENTS.md` §16.0).
pub fn build_ai_provider_with_options(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
) -> Result<Box<dyn AiProviderPort>, PortError> {
    build_ai_provider_extended(
        provider,
        model,
        ollama_endpoint,
        None,
        aws_region,
        secret_store,
    )
}

/// Extended composition factory supporting custom `openai_compatible` and `anthropic_compatible`
/// base URLs alongside all standard providers
/// (`mock | openai | gemini | ollama | bedrock | openai_compatible | anthropic_compatible`).
pub fn build_ai_provider_extended(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    custom_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
) -> Result<Box<dyn AiProviderPort>, PortError> {
    let cfg = AiHttpConfig::default();
    match provider.trim().to_ascii_lowercase().as_str() {
        "openai" => Ok(Box::new(OpenAiAdapter::new(secret_store, model, cfg)?)),
        "gemini" => Ok(Box::new(GeminiAdapter::new(secret_store, model, cfg)?)),
        "ollama" => Ok(Box::new(OllamaAdapter::new(ollama_endpoint, model, cfg)?)),
        "openai_compatible" => Ok(Box::new(OpenAiCompatibleAdapter::new(
            secret_store,
            custom_base_url,
            model,
            cfg,
        )?)),
        "anthropic_compatible" => Ok(Box::new(AnthropicCompatibleAdapter::new(
            secret_store,
            custom_base_url,
            model,
            cfg,
        )?)),
        "bedrock" => {
            let region = aws_region
                .or_else(|| std::env::var("AWS_REGION").ok())
                .unwrap_or_else(|| "us-east-1".to_string());
            Ok(Box::new(BedrockAdapter::new(region, model, secret_store)))
        }
        "mock" | "" => Ok(Box::new(MockAiAdapter::deterministic_offline())),
        other => Err(PortError::not_supported(format!(
            "unsupported AI provider '{other}'; expected mock | openai | gemini | ollama | bedrock | openai_compatible | anthropic_compatible"
        ))),
    }
}

/// Bounded connectivity probe delegated through the composition root so inbound apps never
/// depend directly on `p2a-adapters` (`AGENTS.md` §16.0).
pub async fn probe_ai_provider_connection(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    openai_compatible_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
) -> Result<AiProbeResult, PortError> {
    probe_ai_provider(
        provider,
        model,
        ollama_endpoint,
        openai_compatible_base_url,
        aws_region,
        secret_store,
    )
    .await
}

/// Composition factory for `CloudDiscoveryPort` so inbound apps never depend on `p2a-adapters`.
pub fn build_cloud_discovery_by_target(
    target: &str,
    region: &str,
    ministack_endpoint: Option<&str>,
) -> Result<Box<dyn CloudDiscoveryPort>, PortError> {
    build_cloud_discovery_by_target_with_profile(target, region, None, ministack_endpoint)
}

/// Composition factory for `CloudDiscoveryPort` supporting optional AWS profile (`T4.1`).
pub fn build_cloud_discovery_by_target_with_profile(
    target: &str,
    region: &str,
    profile: Option<String>,
    ministack_endpoint: Option<&str>,
) -> Result<Box<dyn CloudDiscoveryPort>, PortError> {
    match target.trim().to_ascii_lowercase().as_str() {
        "aws" | "aws-live" => {
            #[cfg(feature = "aws-live")]
            {
                Ok(Box::new(p2a_adapters::AwsLiveDiscoveryAdapter::new(
                    p2a_adapters::AwsLiveConfig::new(region, profile),
                )))
            }
            #[cfg(not(feature = "aws-live"))]
            {
                let _ = profile;
                Err(PortError::not_supported(
                    "live AWS discovery requires compiling with `--features aws-live`",
                ))
            }
        }
        "ministack" => Ok(Box::new(MockCloudDiscoveryAdapter::sample_ministack(
            region,
        ))),
        "ministack-live" => {
            let endpoint = ministack_endpoint.unwrap_or("http://127.0.0.1:4566");
            Ok(Box::new(MiniStackDiscoveryAdapter::new(endpoint)))
        }
        "mock" | "aws-mock" | "" => Ok(Box::new(MockCloudDiscoveryAdapter::sample_aws(region))),
        other => Err(PortError::not_supported(format!(
            "unsupported discovery target '{other}'; expected aws | mock | ministack | ministack-live"
        ))),
    }
}

/// Composition factory for optional sandboxed `terraform validate -json` CLI validator (`ECA-3`).
pub fn build_iac_cli_validator(
    binary_path: &Path,
) -> Result<Box<dyn p2a_ports::IacCliValidatorPort>, PortError> {
    Ok(Box::new(p2a_adapters::SandboxedIacCliValidator::new(
        binary_path,
    )?))
}

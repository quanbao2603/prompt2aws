//! Shared composition root wiring `SqliteRepository`, `CatalogRegistry`, `SecretStore`, and AI adapters.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_adapters::{
    AiHttpConfig, BedrockAdapter, GeminiAdapter, MiniStackDiscoveryAdapter, MockAiAdapter,
    MockCloudDiscoveryAdapter, OllamaAdapter, OpenAiAdapter,
};
use p2a_catalog::{CatalogAssetMode, CatalogRegistry};
use p2a_persistence::{PersistenceError, SqliteRepository, WorkspaceProjectStore};
use p2a_ports::{
    AiProviderPort, CloudDiscoveryPort, DefaultApprovalPolicy, PortError, SecretStore,
};
use p2a_security::{
    ApprovalTokenGuard, EnvSecretStore, KeyringSecretStore, LayeredSecretStore, SecretString,
};
use thiserror::Error;

use crate::config::P2aConfig;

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
        let generated_path = dir.join("catalog.generated.json");
        if generated_path.exists() {
            let json = fs::read_to_string(&generated_path)
                .map_err(|e| InfraError::Catalog(format!("failed reading catalog: {e}")))?;
            let generated = CatalogRegistry::parse_generated_catalog_json(&json)
                .map_err(|e| InfraError::Catalog(e.to_string()))?;
            let rules =
                CatalogRegistry::parse_curated_rules_yaml(p2a_catalog::EMBEDDED_CURATED_RULES_YAML)
                    .map_err(|e| InfraError::Catalog(e.to_string()))?;
            let mode = if dir.join("icons").exists() {
                CatalogAssetMode::WithAssets
            } else {
                CatalogAssetMode::MetadataOnly
            };
            let reg = CatalogRegistry::from_parts(generated, rules, mode)
                .map_err(|e| InfraError::Catalog(e.to_string()))?;
            return Ok((reg, Some(dir.to_path_buf())));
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
    let cfg = AiHttpConfig::default();
    match provider.trim().to_ascii_lowercase().as_str() {
        "openai" => Ok(Box::new(OpenAiAdapter::new(secret_store, model, cfg)?)),
        "gemini" => Ok(Box::new(GeminiAdapter::new(secret_store, model, cfg)?)),
        "ollama" => Ok(Box::new(OllamaAdapter::new(ollama_endpoint, model, cfg)?)),
        "bedrock" => {
            let region = aws_region
                .or_else(|| std::env::var("AWS_REGION").ok())
                .unwrap_or_else(|| "us-east-1".to_string());
            Ok(Box::new(BedrockAdapter::new(region, model, secret_store)))
        }
        "mock" | "" => Ok(Box::new(MockAiAdapter::deterministic_offline())),
        other => Err(PortError::not_supported(format!(
            "unsupported AI provider '{other}'; expected mock | openai | gemini | ollama | bedrock"
        ))),
    }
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

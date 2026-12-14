//! Single Composition Root (`AppContainer`) assembling `Arc<AppServices>` (`AGENTS.md` §16.0, `P0-6`, `P1-7`).
//!
//! All outbound adapters (`SqliteRepository`, `WorkspaceProjectStore`, `FsIconAssetResolver`,
//! `OfficialCatalogSyncAdapter`, `InMemoryModelProfileStore`, `DefaultAiProviderFactory`,
//! `DefaultAiProviderProbe`, `DefaultCloudDiscoveryFactory`, `ApprovalTokenGuard`, `SecretStore`)
//! are wired ONCE here and injected into inbound entrypoints strictly as `Arc<AppServices>`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use p2a_application::{
    AppServicePorts, AppServices, ArchitectureGovernanceService, CatalogService,
    DefaultApprovalPolicy, IacService, ModelProfileService, PricingService, RuntimeRunService,
    SampleDocumentService, SimulationService, ValidationService,
};
use p2a_catalog::CatalogRegistry;
use p2a_persistence::{
    FileWorkspaceLeaseManager, InMemoryWorkspaceLeaseManager, SqliteRepository,
    WorkspaceProjectStore, WorkspaceWriteLock,
};
use p2a_ports::cloud::AwsProfileDiscoveryPort;
use p2a_ports::{
    AiProviderFactoryPort, AiProviderProbePort, ApprovalTokenVerifierPort, AuditLogPort,
    CatalogSyncPort, ChatHistoryRepository, CloudDiscoveryFactoryPort, CloudPricingPort,
    DocumentRepository, DriftIntentRepository, EntropySourcePort, IacCliValidatorPort,
    IconAssetResolverPort, ModelProfileMetadataRepository, ModelProfileStore, ModelStorageMode,
    PolicyPort, RuntimeRunRepository, SecretStore, VersionRepository, WorkspaceIacFilePort,
    WorkspaceLeasePort, WorkspaceWatermarkPort,
};
use p2a_security::{
    load_or_create_workspace_approval_guard, new_random_approval_guard, ApprovalTokenGuard,
    EnvSecretStore, InMemorySecretStore, KeyringSecretStore, LayeredSecretStore, OsEntropySource,
    OutboundNetPolicy,
};

use crate::cloud_adapters::OsAwsProfileDiscovery;
use crate::config::P2aConfig;
use crate::icon_sync::{
    default_icon_cache_dir, load_catalog_with_assets_from_dir, SvgAssetMap,
    GENERATED_CATALOG_FILENAME,
};
use crate::logging::log_redacted_stderr;
use crate::port_adapters::{
    DefaultAiProviderFactory, DefaultAiProviderProbe, DefaultCloudDiscoveryFactory,
    FsIconAssetResolver, OfficialCatalogSyncAdapter, PersistentModelProfileStore,
};
use crate::wiring::{build_default_secret_store, build_iac_cli_validator, InfraError};

/// Configuration controlling how `AppContainer::build` wires persistence, catalog, and policies.
#[derive(Debug, Clone)]
pub struct AppContainerConfig {
    pub config: P2aConfig,
    /// Optional explicit path to a sandboxed `terraform` / `tofu` binary for `IacCliValidatorPort`.
    pub iac_cli_binary: Option<PathBuf>,
    /// Optional explicit SSRF outbound network policy override (for offline loopback tests only).
    pub outbound_net_policy_override: Option<OutboundNetPolicy>,
    /// Uses an ephemeral in-memory SQLite database instead of `config.db_path`.
    pub use_in_memory_db: bool,
    /// Forces embedded metadata-only catalog snapshot without probing local `~/.prompt2aws/icons`.
    pub use_embedded_catalog_only: bool,
    /// Uses `EnvSecretStore` instead of OS Keyring + Env layered secret store (useful for headless tests).
    pub disable_os_keyring: bool,
}

impl Default for AppContainerConfig {
    fn default() -> Self {
        Self::from_p2a_config(P2aConfig::default())
    }
}

impl AppContainerConfig {
    pub fn from_p2a_config(config: P2aConfig) -> Self {
        Self {
            config,
            iac_cli_binary: None,
            outbound_net_policy_override: None,
            use_in_memory_db: false,
            use_embedded_catalog_only: false,
            disable_os_keyring: false,
        }
    }

    pub fn in_memory(workspace_dir: PathBuf) -> Self {
        Self {
            config: P2aConfig {
                workspace_dir,
                ..Default::default()
            },
            iac_cli_binary: None,
            outbound_net_policy_override: None,
            use_in_memory_db: true,
            use_embedded_catalog_only: true,
            disable_os_keyring: true,
        }
    }
}

/// Single Hexagonal Composition Root constructed once at application startup (`main.rs`).
pub struct AppContainer {
    pub config: P2aConfig,
    pub services: Arc<AppServices>,
    pub workspace_fs: WorkspaceProjectStore,
    pub catalog_root: Arc<RwLock<Option<PathBuf>>>,
    outbound_net_policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl std::fmt::Debug for AppContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppContainer")
            .field("config", &self.config)
            .field("services", &self.services)
            .finish()
    }
}

impl AppContainer {
    /// Builds the full wired `AppContainer` and its shared `Arc<AppServices>` aggregate.
    pub fn build(container_cfg: AppContainerConfig) -> Result<Self, InfraError> {
        let config = container_cfg.config;
        let repo = if container_cfg.use_in_memory_db {
            Arc::new(SqliteRepository::open_in_memory()?)
        } else {
            Arc::new(SqliteRepository::open(&config.db_path)?)
        };
        let workspace_fs = WorkspaceProjectStore::new(&config.workspace_dir)?;

        let (initial_catalog, initial_root, initial_assets) =
            if container_cfg.use_embedded_catalog_only {
                let embedded = CatalogRegistry::from_embedded()
                    .map_err(|e| InfraError::Catalog(e.to_string()))?;
                (embedded, None, SvgAssetMap::new())
            } else {
                load_initial_catalog_with_assets(config.catalog_dir.as_deref())?
            };

        let policy_override = Arc::new(RwLock::new(container_cfg.outbound_net_policy_override));
        let shared_catalog_root = Arc::new(RwLock::new(initial_root));
        let shared_verified_assets = Arc::new(RwLock::new(
            (!initial_assets.is_empty()).then_some(initial_assets),
        ));
        let icon_resolver: Arc<dyn IconAssetResolverPort> =
            Arc::new(FsIconAssetResolver::from_shared_state(
                Arc::clone(&shared_catalog_root),
                Arc::clone(&shared_verified_assets),
            ));
        let catalog_sync: Arc<dyn CatalogSyncPort> = Arc::new(
            OfficialCatalogSyncAdapter::new(
                config.catalog_dir.clone(),
                Arc::clone(&shared_catalog_root),
            )
            .with_verified_assets(Arc::clone(&shared_verified_assets))
            .with_policy_override(Arc::clone(&policy_override)),
        );
        let catalog_service = Arc::new(CatalogService::new(
            Arc::new(initial_catalog),
            Some(catalog_sync),
            icon_resolver,
        ));

        let env_secret_store: Arc<dyn SecretStore> = Arc::new(EnvSecretStore::default());
        let (persistent_primary_secrets, secret_store, model_storage_mode): (
            Arc<dyn SecretStore>,
            Arc<dyn SecretStore>,
            ModelStorageMode,
        ) = if container_cfg.disable_os_keyring {
            let mem: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
            (
                Arc::clone(&mem),
                Arc::new(LayeredSecretStore::new(vec![
                    Box::new(mem),
                    Box::new(EnvSecretStore::default()),
                ])),
                ModelStorageMode::Memory,
            )
        } else {
            (
                Arc::new(KeyringSecretStore::new()),
                build_default_secret_store(),
                ModelStorageMode::Keyring,
            )
        };
        let volatile_session_secrets = Arc::new(InMemorySecretStore::new());

        let token_guard: Arc<ApprovalTokenGuard> = if container_cfg.use_in_memory_db {
            Arc::new(new_random_approval_guard()?)
        } else {
            let state_dir = config
                .db_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| config.workspace_dir.join(".prompt2aws"));
            Arc::new(load_or_create_workspace_approval_guard(
                &state_dir.join(".approval_hmac_key"),
            )?)
        };

        let model_metadata_repo: Arc<dyn ModelProfileMetadataRepository> =
            Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>;
        let model_store: Arc<dyn ModelProfileStore> = Arc::new(
            PersistentModelProfileStore::new(
                model_metadata_repo,
                Arc::clone(&secret_store),
                model_storage_mode,
            )
            .with_volatile_session_secrets(volatile_session_secrets),
        );
        let ai_factory: Arc<dyn AiProviderFactoryPort> = Arc::new(DefaultAiProviderFactory::new(
            Arc::clone(&secret_store),
            Arc::clone(&policy_override),
        ));
        let ai_probe: Arc<dyn AiProviderProbePort> = Arc::new(DefaultAiProviderProbe::new(
            Arc::clone(&secret_store),
            Arc::clone(&policy_override),
        ));
        let workspace_lease: Arc<dyn WorkspaceLeasePort> = if container_cfg.use_in_memory_db {
            Arc::new(InMemoryWorkspaceLeaseManager::new())
        } else {
            Arc::new(FileWorkspaceLeaseManager::new(compute_write_lock_path(
                &config.db_path,
                &config.workspace_dir,
            )))
        };

        let model_service = Arc::new(
            ModelProfileService::new(model_store, ai_factory, ai_probe, Arc::clone(&secret_store))
                .with_byok_source_stores(persistent_primary_secrets, env_secret_store)
                .with_workspace_lease(Arc::clone(&workspace_lease)),
        );

        let iac_cli_validator: Option<Arc<dyn IacCliValidatorPort>> =
            match container_cfg.iac_cli_binary.as_deref() {
                Some(bin) => Some(Arc::from(build_iac_cli_validator(bin)?)),
                None => None,
            };

        let docs: Arc<dyn DocumentRepository> = Arc::clone(&repo) as Arc<dyn DocumentRepository>;
        let versions: Arc<dyn VersionRepository> = Arc::clone(&repo) as Arc<dyn VersionRepository>;
        let audit: Arc<dyn AuditLogPort> = Arc::clone(&repo) as Arc<dyn AuditLogPort>;
        let chat_history: Arc<dyn ChatHistoryRepository> =
            Arc::clone(&repo) as Arc<dyn ChatHistoryRepository>;
        let runs: Arc<dyn RuntimeRunRepository> =
            Arc::clone(&repo) as Arc<dyn RuntimeRunRepository>;
        let drift_intents: Arc<dyn DriftIntentRepository> =
            Arc::clone(&repo) as Arc<dyn DriftIntentRepository>;
        let policy: Arc<dyn PolicyPort> = Arc::new(DefaultApprovalPolicy);
        let approval_verifier: Arc<dyn ApprovalTokenVerifierPort> =
            Arc::clone(&token_guard) as Arc<dyn ApprovalTokenVerifierPort>;

        let validator = Arc::new(ValidationService::new(Arc::clone(&catalog_service)));
        let iac = Arc::new(IacService::new(
            Arc::clone(&catalog_service),
            iac_cli_validator,
        ));
        let simulation = Arc::new(SimulationService::new(Arc::clone(&catalog_service)));
        let samples = Arc::new(SampleDocumentService::new(Arc::clone(&catalog_service)));
        let entropy: Arc<dyn EntropySourcePort> = Arc::new(OsEntropySource);
        let runtime_runs = Arc::new(
            RuntimeRunService::new(
                runs,
                Arc::clone(&docs),
                Arc::clone(&versions),
                Arc::clone(&audit),
                Arc::clone(&policy),
                Arc::clone(&approval_verifier),
                Arc::clone(&catalog_service),
                Arc::clone(&entropy),
            )
            .with_drift_intents(drift_intents)
            .with_workspace_lease(Arc::clone(&workspace_lease)),
        );

        let cloud_discovery_factory: Arc<dyn CloudDiscoveryFactoryPort> = Arc::new(
            DefaultCloudDiscoveryFactory::with_policy_override(Arc::clone(&policy_override)),
        );
        let aws_profiles: Arc<dyn AwsProfileDiscoveryPort> = Arc::new(OsAwsProfileDiscovery::new());
        let workspace_iac: Arc<dyn WorkspaceIacFilePort> = Arc::new(workspace_fs.clone());

        let cloud_pricing: Option<Arc<dyn CloudPricingPort>> = {
            #[cfg(feature = "aws-live")]
            {
                let mut aws_cfg = p2a_adapters::AwsLiveConfig::new("us-east-1", None);
                if let Some(policy) = policy_override
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone()
                {
                    aws_cfg = aws_cfg.with_net_policy(policy);
                }
                Some(Arc::new(p2a_adapters::AwsOnlinePricingAdapter::new(
                    aws_cfg,
                )))
            }
            #[cfg(not(feature = "aws-live"))]
            {
                None
            }
        };

        let services = Arc::new(AppServices::from_ports(AppServicePorts {
            catalog: catalog_service,
            validator,
            iac,
            simulation,
            governance: ArchitectureGovernanceService::new(),
            pricing: PricingService::new(),
            samples,
            models: model_service,
            runtime_runs,
            docs,
            versions,
            audit,
            chat_history,
            policy,
            approval_verifier,
            cloud_discovery_factory,
            aws_profiles,
            workspace_iac,
            workspace_lease,
            watermark: Some(Arc::clone(&repo) as Arc<dyn WorkspaceWatermarkPort>),
            cloud_pricing,
            secret_store,
            entropy,
        }));

        Ok(Self {
            config,
            services,
            workspace_fs,
            catalog_root: shared_catalog_root,
            outbound_net_policy_override: policy_override,
        })
    }

    /// Builds a self-contained in-memory `AppContainer` backed by SQLite `:memory:`,
    /// embedded catalog snapshot, ephemeral CSPRNG HMAC key, and `std::env::temp_dir()`.
    pub fn in_memory() -> Result<Self, InfraError> {
        Self::in_memory_with_workspace(&std::env::temp_dir())
    }

    /// Builds an in-memory `AppContainer` scoped to an explicit `workspace_dir`.
    pub fn in_memory_with_workspace(workspace_dir: &Path) -> Result<Self, InfraError> {
        Self::build(AppContainerConfig::in_memory(workspace_dir.to_path_buf()))
    }

    /// Returns a cloned handle to the single shared `Arc<AppServices>` aggregate.
    pub fn services(&self) -> Arc<AppServices> {
        Arc::clone(&self.services)
    }

    /// Configures an explicit outbound SSRF policy override shared by both AI factory and probe
    /// (intended exclusively for offline loopback contract tests).
    pub fn set_outbound_net_policy_override(&self, policy: Option<OutboundNetPolicy>) {
        let mut guard = self
            .outbound_net_policy_override
            .write()
            .unwrap_or_else(|p| p.into_inner());
        *guard = policy;
    }

    /// Reads the active outbound SSRF policy override, if configured.
    pub fn outbound_net_policy_override(&self) -> Option<OutboundNetPolicy> {
        self.outbound_net_policy_override
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Returns the workspace-scoped path of the cross-process single-writer lock file.
    pub fn write_lock_path(&self) -> PathBuf {
        compute_write_lock_path(&self.config.db_path, &self.config.workspace_dir)
    }

    /// Acquires the cross-process RAII single-writer lease lock (`WorkspaceWriteLock`) for
    /// coordinating CLI, Web Server, and MCP mutations against the same workspace (`P1-5`).
    pub fn acquire_write_lock(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<WorkspaceWriteLock, InfraError> {
        Ok(WorkspaceWriteLock::acquire(
            &self.write_lock_path(),
            owner,
            now_epoch_secs,
            lease_ttl_secs,
        )?)
    }

    /// Atomically stages and commits a multi-file directory bundle (e.g., generated Terraform
    /// `.tf` files) under `workspace_dir` with rollback on failure (`P1-5`).
    pub fn write_directory_staged(
        &self,
        target_dir: &Path,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), InfraError> {
        Ok(self
            .workspace_fs
            .write_directory_staged(target_dir, files)?)
    }
}

fn compute_write_lock_path(db_path: &Path, workspace_dir: &Path) -> PathBuf {
    let state_dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace_dir.join(".prompt2aws"));
    state_dir.join(".workspace_write.lock")
}

pub(crate) fn load_initial_catalog(
    explicit_dir: Option<&Path>,
) -> Result<(CatalogRegistry, Option<PathBuf>), InfraError> {
    load_initial_catalog_with_assets(explicit_dir).map(|(reg, root, _)| (reg, root))
}

fn load_initial_catalog_with_assets(
    explicit_dir: Option<&Path>,
) -> Result<(CatalogRegistry, Option<PathBuf>, SvgAssetMap), InfraError> {
    if let Some(dir) = explicit_dir {
        if !dir.is_dir() {
            return Err(InfraError::Catalog(format!(
                "explicit catalog directory '{}' does not exist or is not a directory",
                dir.display()
            )));
        }
        let (reg, assets) = load_catalog_with_assets_from_dir(dir)?;
        return Ok((reg, Some(dir.to_path_buf()), assets));
    }
    if let Some(cache_dir) =
        default_icon_cache_dir().filter(|d| d.join(GENERATED_CATALOG_FILENAME).is_file())
    {
        match load_catalog_with_assets_from_dir(&cache_dir) {
            Ok((reg, assets)) => return Ok((reg, Some(cache_dir), assets)),
            Err(err) => log_redacted_stderr(
                "WARN",
                "catalog",
                &format!(
                    "ignoring local icon cache at '{}' due to verification failure: {err}",
                    cache_dir.display()
                ),
            ),
        }
    }
    let embedded =
        CatalogRegistry::from_embedded().map_err(|e| InfraError::Catalog(e.to_string()))?;
    Ok((embedded, None, SvgAssetMap::new()))
}

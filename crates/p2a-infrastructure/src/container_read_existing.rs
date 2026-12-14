//! Zero-write `read-existing` composition path (`AppContainer::build_read_existing`, `SPEC.md §3.4`).
//!
//! Guarantees zero `fs::create_dir_all`, zero SQLite migrations, zero `.approval_hmac_key`
//! creation, and zero icon cache writes while preserving live WAL commit visibility.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use p2a_application::{
    AppServicePorts, AppServices, ArchitectureGovernanceService, CatalogService,
    DefaultApprovalPolicy, IacService, ModelProfileService, PricingService, RuntimeRunService,
    SampleDocumentService, SimulationService, ValidationService,
};
use p2a_catalog::CatalogRegistry;
use p2a_persistence::{
    persistence_error_codes, PersistenceError, SqliteRepository, WorkspaceProjectStore,
    CURRENT_DB_MIGRATION_VERSION,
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
    new_random_approval_guard, ApprovalTokenGuard, EnvSecretStore, InMemorySecretStore,
    KeyringSecretStore, LayeredSecretStore, OsEntropySource,
};

use crate::cloud_adapters::OsAwsProfileDiscovery;
use crate::config::P2aConfig;
use crate::container::{load_initial_catalog, AppContainer, AppContainerConfig};
use crate::port_adapters::{
    DefaultAiProviderFactory, DefaultAiProviderProbe, DefaultCloudDiscoveryFactory,
    FsIconAssetResolver, PersistentModelProfileStore,
};
use crate::read_existing_repo::{
    MissingWorkspaceIacGuard, ReadExistingFallbackRepo, ReadOnlyCatalogSyncGuard,
    ReadOnlyWorkspaceLeaseManager,
};
use crate::wiring::{build_default_secret_store, build_iac_cli_validator, InfraError};

/// Schema readiness state reported by `AppContainer::build_read_existing` (`SPEC.md §3.4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadExistingDbState {
    Ready { version: i64 },
    NotInitialized,
    MigrationRequired { current: i64, expected: i64 },
    FutureMigration { current: i64, expected: i64 },
}

/// Read-only infrastructure container constructed by `AppContainer::build_read_existing`.
pub struct ReadExistingContainer {
    pub config: P2aConfig,
    pub db_state: ReadExistingDbState,
    pub services: Arc<AppServices>,
    pub workspace_fs: Option<WorkspaceProjectStore>,
    pub catalog_root: Arc<RwLock<Option<PathBuf>>>,
}

impl std::fmt::Debug for ReadExistingContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadExistingContainer")
            .field("config", &self.config)
            .field("db_state", &self.db_state)
            .finish()
    }
}

impl ReadExistingContainer {
    pub fn services(&self) -> Arc<AppServices> {
        Arc::clone(&self.services)
    }

    pub fn db_state(&self) -> &ReadExistingDbState {
        &self.db_state
    }

    pub fn is_db_ready(&self) -> bool {
        matches!(self.db_state, ReadExistingDbState::Ready { .. })
    }
}

impl AppContainer {
    /// Builds a zero-write `ReadExistingContainer` without creating directories, DB files,
    /// HMAC keys, or icon caches, and without running SQLite migrations (`SPEC.md §3.4`).
    pub fn build_read_existing(
        container_cfg: AppContainerConfig,
    ) -> Result<ReadExistingContainer, InfraError> {
        let config = container_cfg.config;
        let (
            db_state,
            docs,
            versions,
            audit,
            chat_history,
            runs,
            drift_intents,
            model_meta_repo,
            watermark,
        ) = open_read_existing_repos(&config.db_path, container_cfg.use_in_memory_db)?;

        let workspace_fs = if config.workspace_dir.is_dir() {
            Some(WorkspaceProjectStore::open_existing(&config.workspace_dir)?)
        } else {
            None
        };

        let (initial_catalog, initial_root) = if container_cfg.use_embedded_catalog_only {
            let embedded =
                CatalogRegistry::from_embedded().map_err(|e| InfraError::Catalog(e.to_string()))?;
            (embedded, None)
        } else {
            load_initial_catalog(config.catalog_dir.as_deref())?
        };

        let shared_catalog_root = Arc::new(RwLock::new(initial_root));
        let icon_resolver: Arc<dyn IconAssetResolverPort> = Arc::new(
            FsIconAssetResolver::from_shared_root(Arc::clone(&shared_catalog_root)),
        );
        let catalog_sync: Arc<dyn CatalogSyncPort> = Arc::new(ReadOnlyCatalogSyncGuard);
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

        let token_guard: Arc<ApprovalTokenGuard> = Arc::new(new_random_approval_guard()?);
        let policy_override = Arc::new(RwLock::new(container_cfg.outbound_net_policy_override));
        let model_store: Arc<dyn ModelProfileStore> = Arc::new(
            PersistentModelProfileStore::new(
                model_meta_repo,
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
        let workspace_lease: Arc<dyn WorkspaceLeasePort> = Arc::new(ReadOnlyWorkspaceLeaseManager);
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
        let workspace_iac: Arc<dyn WorkspaceIacFilePort> = match &workspace_fs {
            Some(store) => Arc::new(store.clone()),
            None => Arc::new(MissingWorkspaceIacGuard),
        };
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
            watermark,
            cloud_pricing,
            secret_store,
            entropy,
        }));

        Ok(ReadExistingContainer {
            config,
            db_state,
            services,
            workspace_fs,
            catalog_root: shared_catalog_root,
        })
    }
}

type ReadExistingRepoBundle = (
    ReadExistingDbState,
    Arc<dyn DocumentRepository>,
    Arc<dyn VersionRepository>,
    Arc<dyn AuditLogPort>,
    Arc<dyn ChatHistoryRepository>,
    Arc<dyn RuntimeRunRepository>,
    Arc<dyn DriftIntentRepository>,
    Arc<dyn ModelProfileMetadataRepository>,
    Option<Arc<dyn WorkspaceWatermarkPort>>,
);

fn open_read_existing_repos(
    db_path: &Path,
    use_in_memory_db: bool,
) -> Result<ReadExistingRepoBundle, InfraError> {
    if use_in_memory_db {
        let repo = Arc::new(SqliteRepository::open_in_memory()?);
        return Ok(bundle_from_sqlite(
            ReadExistingDbState::Ready {
                version: CURRENT_DB_MIGRATION_VERSION,
            },
            repo,
        ));
    }
    if !db_path.is_file() {
        let stub = Arc::new(ReadExistingFallbackRepo::not_initialized());
        return Ok(bundle_from_stub(ReadExistingDbState::NotInitialized, stub));
    }
    match SqliteRepository::open_read_existing(db_path) {
        Ok(repo) => {
            let repo = Arc::new(repo);
            Ok(bundle_from_sqlite(
                ReadExistingDbState::Ready {
                    version: CURRENT_DB_MIGRATION_VERSION,
                },
                repo,
            ))
        }
        Err(PersistenceError::Coded { code, .. })
            if code == persistence_error_codes::MIGRATION_REQUIRED =>
        {
            let current = SqliteRepository::probe_schema_version_read_only(db_path).unwrap_or(0);
            let stub = Arc::new(ReadExistingFallbackRepo::migration_required(current));
            Ok(bundle_from_stub(
                ReadExistingDbState::MigrationRequired {
                    current,
                    expected: CURRENT_DB_MIGRATION_VERSION,
                },
                stub,
            ))
        }
        Err(PersistenceError::Coded { code, .. })
            if code == persistence_error_codes::FUTURE_MIGRATION =>
        {
            let current = SqliteRepository::probe_schema_version_read_only(db_path)
                .unwrap_or(CURRENT_DB_MIGRATION_VERSION + 1);
            let stub = Arc::new(ReadExistingFallbackRepo::future_migration(current));
            Ok(bundle_from_stub(
                ReadExistingDbState::FutureMigration {
                    current,
                    expected: CURRENT_DB_MIGRATION_VERSION,
                },
                stub,
            ))
        }
        Err(err) => Err(InfraError::Persistence(err)),
    }
}

fn bundle_from_sqlite(
    state: ReadExistingDbState,
    repo: Arc<SqliteRepository>,
) -> ReadExistingRepoBundle {
    (
        state,
        Arc::clone(&repo) as Arc<dyn DocumentRepository>,
        Arc::clone(&repo) as Arc<dyn VersionRepository>,
        Arc::clone(&repo) as Arc<dyn AuditLogPort>,
        Arc::clone(&repo) as Arc<dyn ChatHistoryRepository>,
        Arc::clone(&repo) as Arc<dyn RuntimeRunRepository>,
        Arc::clone(&repo) as Arc<dyn DriftIntentRepository>,
        Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>,
        Some(Arc::clone(&repo) as Arc<dyn WorkspaceWatermarkPort>),
    )
}

fn bundle_from_stub(
    state: ReadExistingDbState,
    stub: Arc<ReadExistingFallbackRepo>,
) -> ReadExistingRepoBundle {
    (
        state,
        Arc::clone(&stub) as Arc<dyn DocumentRepository>,
        Arc::clone(&stub) as Arc<dyn VersionRepository>,
        Arc::clone(&stub) as Arc<dyn AuditLogPort>,
        Arc::clone(&stub) as Arc<dyn ChatHistoryRepository>,
        Arc::clone(&stub) as Arc<dyn RuntimeRunRepository>,
        Arc::clone(&stub) as Arc<dyn DriftIntentRepository>,
        Arc::clone(&stub) as Arc<dyn ModelProfileMetadataRepository>,
        None,
    )
}

//! Shared `AppServices` assembly helper deduplicating `AppContainer::build` and
//! `AppContainer::build_read_existing` while keeping verified `SvgAssetMap` caching
//! consistent across both modes (`S2-1`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use p2a_adapters::{
    build_optional_aws_cloud_ports, build_optional_aws_sso_auth, default_icon_cache_dir,
    load_catalog_with_assets_from_dir, CatalogArchiveSyncAdapter, DefaultAiProviderFactory,
    DefaultAiProviderProbe, DefaultCloudDiscoveryFactory, FsIconAssetResolver,
    GithubReleaseUpdateAdapter, OfficialAwsBulkPricingSyncAdapter, OfficialCatalogSyncAdapter,
    OsAwsProfileDiscovery, OsClock, SvgAssetMap, GENERATED_CATALOG_FILENAME,
};
use p2a_application::{
    AppServicePortOverrides, AppServicePorts, AppServices, ArchitectureGovernanceService,
    CatalogService, DefaultApprovalPolicy, IacService, LruLayoutCache, ModelProfileService,
    PricingService, SampleDocumentService, SimulationService, ValidationService,
};
use p2a_catalog::CatalogRegistry;
use p2a_persistence::{
    PersistentModelProfileStore, SqliteRepository, WorkspaceFileReader, WorkspaceProjectStore,
    WorkspaceRuntimeDescriptorStore, WorkspaceWaiverRepo,
};
use p2a_ports::cloud::AwsProfileDiscoveryPort;
use p2a_ports::{
    AiProviderFactoryPort, AiProviderProbePort, ApprovalTokenVerifierPort, AuditLogPort,
    CatalogArchiveSyncPort, CatalogCacheReader, CatalogRemoteSyncer, ChatHistoryRepository,
    CloudDiscoveryFactoryPort, CloudPricingFactoryPort, DocumentReadPort, DocumentWritePort,
    DriftIntentRepository, EndpointUrlValidatorPort, EntropySourcePort, HistoryCursorPort,
    IacCliValidatorPort, IconAssetResolverPort, ModelProfileMetadataRepository,
    ModelProfileRepository, PolicyPort, PricingBulkSyncPort, PricingQuoteCachePort,
    ProposalLifecyclePort, ProposalQueryPort, ReleaseUpdatePort, RuntimeRunStore, SecretReader,
    SecretStore, SecretWriter, SessionByokStore, VersionSnapshotPort, WorkspaceFileReadPort,
    WorkspaceIacReader, WorkspaceIacWriter, WorkspaceLeasePort, WorkspaceRuntimeDescriptorPort,
    WorkspaceWaiverPort, WorkspaceWatermarkPort,
};
use p2a_security::{ApprovalTokenGuard, InMemorySecretStore, OutboundNetPolicy};

use crate::config::P2aConfig;
use crate::logging::log_redacted_stderr;
use crate::read_existing_repo::{
    MissingWorkspaceIacGuard, ReadOnlyCatalogSyncGuard, ReadOnlyRuntimeDescriptorGuard,
    ReadOnlyWaiverGuard,
};
use crate::wiring::{
    build_iac_cli_validator, build_secret_layer_bundle, CompositeEndpointValidator, InfraError,
};

pub(crate) struct SharedContainerRepos {
    pub(crate) doc_reads: Arc<dyn DocumentReadPort>,
    pub(crate) doc_writes: Arc<dyn DocumentWritePort>,
    pub(crate) history_cursor: Arc<dyn HistoryCursorPort>,
    pub(crate) versions: Arc<dyn VersionSnapshotPort>,
    pub(crate) audit: Arc<dyn AuditLogPort>,
    pub(crate) chat_history: Arc<dyn ChatHistoryRepository>,
    pub(crate) run_store: Arc<dyn RuntimeRunStore>,
    pub(crate) proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
    pub(crate) proposal_queries: Arc<dyn ProposalQueryPort>,
    pub(crate) drift_intents: Arc<dyn DriftIntentRepository>,
    pub(crate) model_metadata_repo: Arc<dyn ModelProfileMetadataRepository>,
    pub(crate) pricing_quote_cache: Option<Arc<dyn PricingQuoteCachePort>>,
    pub(crate) watermark: Option<Arc<dyn WorkspaceWatermarkPort>>,
}

impl SharedContainerRepos {
    pub(crate) fn from_sqlite(repo: &SqliteRepository, include_pricing_cache: bool) -> Self {
        let docs_repo = Arc::new(repo.documents());
        let proposals_repo = Arc::new(repo.proposals());
        Self {
            doc_reads: Arc::clone(&docs_repo) as Arc<dyn DocumentReadPort>,
            doc_writes: Arc::clone(&docs_repo) as Arc<dyn DocumentWritePort>,
            history_cursor: docs_repo as Arc<dyn HistoryCursorPort>,
            versions: Arc::new(repo.versions()) as Arc<dyn VersionSnapshotPort>,
            audit: Arc::new(repo.audit()) as Arc<dyn AuditLogPort>,
            chat_history: Arc::new(repo.chat()) as Arc<dyn ChatHistoryRepository>,
            run_store: Arc::clone(&proposals_repo) as Arc<dyn RuntimeRunStore>,
            proposal_lifecycle: Arc::clone(&proposals_repo) as Arc<dyn ProposalLifecyclePort>,
            proposal_queries: proposals_repo as Arc<dyn ProposalQueryPort>,
            drift_intents: Arc::new(repo.drift_intents()) as Arc<dyn DriftIntentRepository>,
            model_metadata_repo: Arc::new(repo.model_profiles())
                as Arc<dyn ModelProfileMetadataRepository>,
            pricing_quote_cache: include_pricing_cache
                .then(|| Arc::new(repo.pricing_cache()) as Arc<dyn PricingQuoteCachePort>),
            watermark: Some(Arc::new(repo.watermark()) as Arc<dyn WorkspaceWatermarkPort>),
        }
    }
}

pub(crate) struct SharedAssemblyParams<'a> {
    pub(crate) config: &'a P2aConfig,
    pub(crate) iac_cli_binary: Option<&'a Path>,
    pub(crate) outbound_net_policy_override: Option<OutboundNetPolicy>,
    pub(crate) use_embedded_catalog_only: bool,
    pub(crate) disable_os_keyring: bool,
    pub(crate) read_only_mode: bool,
    pub(crate) repos: SharedContainerRepos,
    pub(crate) workspace_fs: Option<&'a WorkspaceProjectStore>,
    pub(crate) workspace_lease: Arc<dyn WorkspaceLeasePort>,
    pub(crate) token_guard: Arc<ApprovalTokenGuard>,
    pub(crate) entropy: Arc<dyn EntropySourcePort>,
}

pub(crate) struct SharedAssembledOutputs {
    pub(crate) services: Arc<AppServices>,
    pub(crate) catalog_root: Arc<RwLock<Option<PathBuf>>>,
    pub(crate) outbound_net_policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

pub(crate) fn load_initial_catalog_with_assets(
    explicit_dir: Option<&Path>,
) -> Result<(CatalogRegistry, Option<PathBuf>, SvgAssetMap), InfraError> {
    if let Some(dir) = explicit_dir {
        if !dir.is_dir() {
            return Err(InfraError::Catalog(format!(
                "explicit catalog directory '{}' does not exist or is not a directory",
                dir.display()
            )));
        }
        let (reg, assets) = load_catalog_with_assets_from_dir(dir)
            .map_err(|err| InfraError::Catalog(err.to_string()))?;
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

pub(crate) fn assemble_shared_app_services(
    params: SharedAssemblyParams<'_>,
) -> Result<SharedAssembledOutputs, InfraError> {
    let (initial_catalog, initial_root, initial_assets) = if params.use_embedded_catalog_only {
        let embedded =
            CatalogRegistry::from_embedded().map_err(|e| InfraError::Catalog(e.to_string()))?;
        (embedded, None, SvgAssetMap::new())
    } else {
        load_initial_catalog_with_assets(params.config.catalog_dir.as_deref())?
    };

    let policy_override = Arc::new(RwLock::new(params.outbound_net_policy_override));
    let shared_catalog_root = Arc::new(RwLock::new(initial_root));
    let shared_verified_assets = Arc::new(RwLock::new(
        (!initial_assets.is_empty()).then_some(initial_assets),
    ));
    let icon_resolver: Arc<dyn IconAssetResolverPort> =
        Arc::new(FsIconAssetResolver::from_shared_state(
            Arc::clone(&shared_catalog_root),
            Arc::clone(&shared_verified_assets),
        ));

    type CatalogSyncPair = (
        Option<Arc<dyn CatalogCacheReader>>,
        Option<Arc<dyn CatalogRemoteSyncer>>,
    );
    let (catalog_cache_reader, catalog_remote_syncer): CatalogSyncPair = if params.read_only_mode {
        let guard = Arc::new(ReadOnlyCatalogSyncGuard::new(
            params.config.catalog_dir.clone(),
            Arc::clone(&shared_catalog_root),
            Some(Arc::clone(&shared_verified_assets)),
        ));
        (Some(guard as Arc<dyn CatalogCacheReader>), None)
    } else {
        let sync_adapter = Arc::new(
            OfficialCatalogSyncAdapter::new(
                params.config.catalog_dir.clone(),
                Arc::clone(&shared_catalog_root),
            )
            .with_verified_assets(Arc::clone(&shared_verified_assets))
            .with_policy_override(Arc::clone(&policy_override)),
        );
        (
            Some(Arc::clone(&sync_adapter) as Arc<dyn CatalogCacheReader>),
            Some(sync_adapter as Arc<dyn CatalogRemoteSyncer>),
        )
    };
    let catalog_service = Arc::new(CatalogService::new(
        Arc::new(initial_catalog),
        catalog_cache_reader,
        catalog_remote_syncer,
        icon_resolver,
    ));

    let secrets = build_secret_layer_bundle(params.disable_os_keyring);
    let secret_reader: Arc<dyn SecretReader> =
        Arc::clone(&secrets.layered) as Arc<dyn SecretReader>;
    let secret_writer: Arc<dyn SecretWriter> =
        Arc::clone(&secrets.layered) as Arc<dyn SecretWriter>;
    let volatile_session_secrets = Arc::new(InMemorySecretStore::new());

    let model_store_concrete = Arc::new(
        PersistentModelProfileStore::new(
            params.repos.model_metadata_repo,
            secrets.layered as Arc<dyn SecretStore>,
            secrets.storage_mode,
        )
        .with_volatile_session_secrets(volatile_session_secrets),
    );
    let model_profiles: Arc<dyn ModelProfileRepository> =
        Arc::clone(&model_store_concrete) as Arc<dyn ModelProfileRepository>;
    let session_byok: Arc<dyn SessionByokStore> = model_store_concrete as Arc<dyn SessionByokStore>;

    let ai_factory_concrete = Arc::new(DefaultAiProviderFactory::new(
        Arc::clone(&secret_reader),
        Arc::clone(&policy_override),
    ));
    let ai_factory: Arc<dyn AiProviderFactoryPort> =
        Arc::clone(&ai_factory_concrete) as Arc<dyn AiProviderFactoryPort>;
    let ai_endpoint_validator: Arc<dyn EndpointUrlValidatorPort> =
        ai_factory_concrete as Arc<dyn EndpointUrlValidatorPort>;
    let endpoint_validator: Arc<dyn EndpointUrlValidatorPort> =
        Arc::new(CompositeEndpointValidator::new(ai_endpoint_validator));
    let ai_probe: Arc<dyn AiProviderProbePort> = Arc::new(DefaultAiProviderProbe::new(
        Arc::clone(&secret_reader),
        Arc::clone(&policy_override),
    ));

    let shared_clock: Arc<dyn p2a_ports::ClockPort> = Arc::new(OsClock::new());
    let model_service = Arc::new(
        ModelProfileService::new(
            model_profiles,
            session_byok,
            ai_factory,
            Arc::clone(&endpoint_validator),
            ai_probe,
            Arc::clone(&secret_reader),
        )
        .with_byok_source_stores(secrets.persistent_primary, secrets.env_reader)
        .with_workspace_lease(Arc::clone(&params.workspace_lease))
        .with_clock(Arc::clone(&shared_clock)),
    );

    let iac_cli_validator: Option<Arc<dyn IacCliValidatorPort>> = match params.iac_cli_binary {
        Some(bin) => Some(Arc::from(build_iac_cli_validator(bin)?)),
        None => None,
    };

    let policy: Arc<dyn PolicyPort> = Arc::new(DefaultApprovalPolicy);
    let approval_verifier: Arc<dyn ApprovalTokenVerifierPort> =
        Arc::clone(&params.token_guard) as Arc<dyn ApprovalTokenVerifierPort>;

    let validator = Arc::new(ValidationService::new(Arc::clone(&catalog_service)));
    let iac = Arc::new(IacService::new(
        Arc::clone(&catalog_service),
        iac_cli_validator,
    ));
    let simulation = Arc::new(SimulationService::new(Arc::clone(&catalog_service)));
    let samples = Arc::new(SampleDocumentService::new(Arc::clone(&catalog_service)));

    let cloud_discovery_factory_concrete =
        DefaultCloudDiscoveryFactory::with_policy_override(Arc::clone(&policy_override));
    let cloud_pricing_factory: Arc<dyn CloudPricingFactoryPort> =
        Arc::new(cloud_discovery_factory_concrete.clone());
    let cloud_discovery_factory: Arc<dyn CloudDiscoveryFactoryPort> =
        Arc::new(cloud_discovery_factory_concrete);
    let pricing_bulk_sync: Option<Arc<dyn PricingBulkSyncPort>> = if params.read_only_mode {
        None
    } else {
        Some(Arc::new(
            OfficialAwsBulkPricingSyncAdapter::new(None)
                .with_policy_override(Arc::clone(&policy_override)),
        ) as Arc<dyn PricingBulkSyncPort>)
    };
    let aws_profiles: Arc<dyn AwsProfileDiscoveryPort> = Arc::new(OsAwsProfileDiscovery::new());
    let (workspace_iac_reader, workspace_iac_writer): (
        Arc<dyn WorkspaceIacReader>,
        Arc<dyn WorkspaceIacWriter>,
    ) = match params.workspace_fs {
        Some(store) => {
            let s = Arc::new(store.clone());
            (
                Arc::clone(&s) as Arc<dyn WorkspaceIacReader>,
                s as Arc<dyn WorkspaceIacWriter>,
            )
        }
        None => {
            let g = Arc::new(MissingWorkspaceIacGuard);
            (
                Arc::clone(&g) as Arc<dyn WorkspaceIacReader>,
                g as Arc<dyn WorkspaceIacWriter>,
            )
        }
    };

    let cloud_ports = build_optional_aws_cloud_ports(&policy_override);
    let aws_sso_auth = build_optional_aws_sso_auth(&policy_override, Arc::clone(&params.entropy));
    let ministack_sandbox: Option<Arc<dyn p2a_ports::MiniStackSandboxPort>> =
        (!params.read_only_mode).then(|| {
            Arc::new(p2a_adapters::MiniStackSandboxAdapter::with_policy_override(
                Arc::clone(&policy_override),
            )) as Arc<dyn p2a_ports::MiniStackSandboxPort>
        });

    let workspace_root_opt = params
        .workspace_fs
        .map(WorkspaceProjectStore::root)
        .or_else(|| (!params.read_only_mode).then_some(params.config.workspace_dir.as_path()));
    let workspace_files: Option<Arc<dyn WorkspaceFileReadPort>> = workspace_root_opt
        .map(|root| Arc::new(WorkspaceFileReader::new(root)) as Arc<dyn WorkspaceFileReadPort>);
    let workspace_waivers: Option<Arc<dyn WorkspaceWaiverPort>> = workspace_root_opt.map(|root| {
        let repo = WorkspaceWaiverRepo::new(root, Arc::clone(&params.entropy));
        if params.read_only_mode {
            Arc::new(ReadOnlyWaiverGuard(repo)) as Arc<dyn WorkspaceWaiverPort>
        } else {
            Arc::new(repo) as Arc<dyn WorkspaceWaiverPort>
        }
    });
    let runtime_descriptor_store: Option<Arc<dyn WorkspaceRuntimeDescriptorPort>> =
        workspace_root_opt.map(|root| {
            let store = WorkspaceRuntimeDescriptorStore::new(root, Arc::clone(&params.entropy));
            if params.read_only_mode {
                Arc::new(ReadOnlyRuntimeDescriptorGuard(store))
                    as Arc<dyn WorkspaceRuntimeDescriptorPort>
            } else {
                Arc::new(store) as Arc<dyn WorkspaceRuntimeDescriptorPort>
            }
        });
    let catalog_archive_sync: Option<Arc<dyn CatalogArchiveSyncPort>> = (!params.read_only_mode)
        .then(|| {
            Arc::new(CatalogArchiveSyncAdapter::new(
                params.config.catalog_dir.clone(),
                Arc::clone(&shared_catalog_root),
                Arc::clone(&shared_verified_assets),
            )) as Arc<dyn CatalogArchiveSyncPort>
        });

    let release_update: Option<Arc<dyn ReleaseUpdatePort>> =
        Some(Arc::new(GithubReleaseUpdateAdapter::new(
            env!("CARGO_PKG_VERSION"),
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf)),
            Arc::clone(&shared_clock),
            Arc::clone(&policy_override),
        )) as Arc<dyn ReleaseUpdatePort>);

    let services = Arc::new(
        AppServices::from_ports(AppServicePorts {
            catalog: catalog_service,
            validator,
            iac,
            simulation,
            governance: ArchitectureGovernanceService::new(),
            pricing: PricingService::new(),
            samples,
            models: model_service,
            run_store: params.repos.run_store,
            proposal_lifecycle: params.repos.proposal_lifecycle,
            proposal_queries: params.repos.proposal_queries,
            drift_intents: Some(params.repos.drift_intents),
            doc_reads: params.repos.doc_reads,
            doc_writes: params.repos.doc_writes,
            history_cursor: params.repos.history_cursor,
            versions: params.repos.versions,
            audit: params.repos.audit,
            chat_history: params.repos.chat_history,
            policy,
            approval_verifier,
            cloud_discovery_factory,
            aws_profiles,
            workspace_iac_reader,
            workspace_iac_writer,
            workspace_lease: params.workspace_lease,
            watermark: params.repos.watermark,
            cloud_pricing: cloud_ports.pricing,
            cloud_logs: cloud_ports.logs,
            cloud_governance: cloud_ports.governance,
            secret_reader,
            secret_writer,
            entropy: params.entropy,
        })
        .with_port_overrides(AppServicePortOverrides {
            layout_cache: Some(Arc::new(LruLayoutCache::new())),
            endpoint_validator: Some(endpoint_validator),
            cloud_pricing_factory: Some(Some(cloud_pricing_factory)),
            aws_sso_auth: Some(aws_sso_auth),
            pricing_bulk_sync: Some(pricing_bulk_sync),
            pricing_quote_cache: Some(params.repos.pricing_quote_cache),
            clock: Some(shared_clock),
            workspace_files: Some(workspace_files),
            workspace_waivers: Some(workspace_waivers),
            runtime_descriptor_store: Some(runtime_descriptor_store),
            catalog_archive_sync: Some(catalog_archive_sync),
            ministack_sandbox: Some(ministack_sandbox),
            release_update: Some(release_update),
            ..Default::default()
        }),
    );

    Ok(SharedAssembledOutputs {
        services,
        catalog_root: shared_catalog_root,
        outbound_net_policy_override: policy_override,
    })
}

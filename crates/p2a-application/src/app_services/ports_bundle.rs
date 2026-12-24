//! Pure service subset (`PureAppServices`) and port construction bundles (`AppServicePorts`, `AppServicePortOverrides`).

use std::sync::Arc;

use p2a_export::{DrawioImportOptions, NoIconAssets};
use p2a_ports::cloud::AwsProfileDiscoveryPort;
use p2a_ports::{
    ApprovalTokenVerifierPort, AuditLogPort, AwsSsoAuthPort, CancellationCheck,
    CatalogArchiveSyncPort, ChatHistoryRepository, ClockPort, CloudDiscoveryFactoryPort,
    CloudGovernancePort, CloudLogsPort, CloudPricingFactoryPort, CloudPricingPort,
    DocumentReadPort, DocumentWritePort, DriftIntentRepository, EndpointUrlValidatorPort,
    EntropySourcePort, HistoryCursorPort, MiniStackSandboxPort, PolicyPort, PortError,
    PricingBulkSyncPort, PricingQuoteCachePort, ProposalLifecyclePort, ProposalQueryPort,
    ReleaseUpdatePort, RuntimeRunStore, SecretReader, SecretWriter, VersionSnapshotPort,
    WorkspaceFileReadPort, WorkspaceIacReader, WorkspaceIacWriter, WorkspaceLeasePort,
    WorkspaceRuntimeDescriptorPort, WorkspaceWaiverPort, WorkspaceWatermarkPort,
};
use p2a_schema::ArchitectureDocument;
use p2a_validator::ValidatorOptions;

use crate::ai_service::model_profile::ModelProfileService;
use crate::catalog_service::CatalogService;
use crate::catalog_service::ValidationService;
use crate::governance_service::ArchitectureGovernanceService;
use crate::pricing_service::PricingService;
use crate::render_export::iac_service::{IacImportPreviewBundle, IacService};
use crate::render_export::simulation_service::SimulationService;
use crate::render_export::{
    DocumentExportRequest, DocumentExportResult, ExportArchitectureRequest,
    ExportArchitectureResult, ExportArchitectureService, ImportArchitectureResult,
    ImportArchitectureService, LayoutService, LruLayoutCache, RenderArchitectureRequest,
    RenderArchitectureResult,
};
use crate::workspace_service::sample_service::SampleDocumentService;
use crate::ApplicationError;

#[derive(Debug)]
pub(crate) struct UnconfiguredEndpointValidator;

impl EndpointUrlValidatorPort for UnconfiguredEndpointValidator {
    fn normalize_and_validate_endpoint(
        &self,
        protocol: &str,
        _raw_url: &str,
    ) -> Result<String, PortError> {
        Err(PortError::not_configured(format!(
            "EndpointUrlValidatorPort is not wired for protocol '{protocol}'"
        )))
    }
}

/// Zero-persistence, zero-network subset of application services for pure offline execution & unit tests.
#[derive(Clone)]
pub struct PureAppServices {
    pub catalog: Arc<CatalogService>,
    pub validator: Arc<ValidationService>,
    pub iac: Arc<IacService>,
    pub simulation: Arc<SimulationService>,
    pub governance: ArchitectureGovernanceService,
    pub pricing: PricingService,
    pub samples: Arc<SampleDocumentService>,
    pub(crate) layout_cache: Arc<LruLayoutCache>,
}

impl std::fmt::Debug for PureAppServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PureAppServices")
            .field("catalog", &self.catalog)
            .field("iac", &self.iac)
            .finish()
    }
}

impl PureAppServices {
    /// Builds `PureAppServices` backed by the embedded AWS metadata catalog snapshot.
    pub fn from_embedded() -> Result<Self, ApplicationError> {
        let catalog = Arc::new(CatalogService::from_embedded()?);
        Ok(Self::with_catalog(catalog))
    }

    /// Builds `PureAppServices` sharing an existing `Arc<CatalogService>`.
    pub fn with_catalog(catalog: Arc<CatalogService>) -> Self {
        let validator = Arc::new(ValidationService::new(Arc::clone(&catalog)));
        let iac = Arc::new(IacService::new(Arc::clone(&catalog), None));
        let simulation = Arc::new(SimulationService::new(Arc::clone(&catalog)));
        let samples = Arc::new(SampleDocumentService::new(Arc::clone(&catalog)));
        Self {
            catalog,
            validator,
            iac,
            simulation,
            governance: ArchitectureGovernanceService::new(),
            pricing: PricingService::new(),
            samples,
            layout_cache: Arc::new(LruLayoutCache::new()),
        }
    }

    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        LayoutService::with_cache(&snap, Arc::clone(&self.layout_cache))
            .render_architecture_cancellable(doc, request, cancel)
    }

    pub fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::with_cache(&snap, Arc::clone(&self.layout_cache))
            .export_cancellable(doc, request, &NoIconAssets, cancel)
    }

    pub fn export_document(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::with_cache(&snap, Arc::clone(&self.layout_cache))
            .export_document(doc, request, cancel)
    }

    pub fn import_iac_preview_with_layout(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError> {
        self.iac.import_iac_preview_with_layout_cached(
            source_kind,
            source_id,
            content,
            Some(Arc::clone(&self.layout_cache)),
            cancel,
        )
    }

    pub fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ImportArchitectureService::new(&snap).import_drawio(bytes, options, validator_options)
    }
}

/// Complete port bundle accepted by [`crate::AppServices::from_ports`].
pub struct AppServicePorts {
    pub catalog: Arc<CatalogService>,
    pub validator: Arc<ValidationService>,
    pub iac: Arc<IacService>,
    pub simulation: Arc<SimulationService>,
    pub governance: ArchitectureGovernanceService,
    pub pricing: PricingService,
    pub samples: Arc<SampleDocumentService>,
    pub models: Arc<ModelProfileService>,
    pub run_store: Arc<dyn RuntimeRunStore>,
    pub proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
    pub proposal_queries: Arc<dyn ProposalQueryPort>,
    pub drift_intents: Option<Arc<dyn DriftIntentRepository>>,
    pub doc_reads: Arc<dyn DocumentReadPort>,
    pub doc_writes: Arc<dyn DocumentWritePort>,
    pub history_cursor: Arc<dyn HistoryCursorPort>,
    pub versions: Arc<dyn VersionSnapshotPort>,
    pub audit: Arc<dyn AuditLogPort>,
    pub chat_history: Arc<dyn ChatHistoryRepository>,
    pub policy: Arc<dyn PolicyPort>,
    pub approval_verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub cloud_discovery_factory: Arc<dyn CloudDiscoveryFactoryPort>,
    pub cloud_governance: Option<Arc<dyn CloudGovernancePort>>,
    pub aws_profiles: Arc<dyn AwsProfileDiscoveryPort>,
    pub workspace_iac_reader: Arc<dyn WorkspaceIacReader>,
    pub workspace_iac_writer: Arc<dyn WorkspaceIacWriter>,
    pub workspace_lease: Arc<dyn WorkspaceLeasePort>,
    pub watermark: Option<Arc<dyn WorkspaceWatermarkPort>>,
    pub cloud_pricing: Option<Arc<dyn CloudPricingPort>>,
    pub cloud_logs: Option<Arc<dyn CloudLogsPort>>,
    pub secret_reader: Arc<dyn SecretReader>,
    pub secret_writer: Arc<dyn SecretWriter>,
    pub entropy: Arc<dyn EntropySourcePort>,
}

/// Optional selective overrides for constructing test or specialized variants of [`crate::AppServices`].
#[derive(Default)]
pub struct AppServicePortOverrides {
    pub catalog: Option<Arc<CatalogService>>,
    pub validator: Option<Arc<ValidationService>>,
    pub iac: Option<Arc<IacService>>,
    pub simulation: Option<Arc<SimulationService>>,
    pub samples: Option<Arc<SampleDocumentService>>,
    pub models: Option<Arc<ModelProfileService>>,
    pub run_store: Option<Arc<dyn RuntimeRunStore>>,
    pub proposal_lifecycle: Option<Arc<dyn ProposalLifecyclePort>>,
    pub proposal_queries: Option<Arc<dyn ProposalQueryPort>>,
    pub drift_intents: Option<Option<Arc<dyn DriftIntentRepository>>>,
    pub doc_reads: Option<Arc<dyn DocumentReadPort>>,
    pub doc_writes: Option<Arc<dyn DocumentWritePort>>,
    pub history_cursor: Option<Arc<dyn HistoryCursorPort>>,
    pub versions: Option<Arc<dyn VersionSnapshotPort>>,
    pub audit: Option<Arc<dyn AuditLogPort>>,
    pub chat_history: Option<Arc<dyn ChatHistoryRepository>>,
    pub policy: Option<Arc<dyn PolicyPort>>,
    pub approval_verifier: Option<Arc<dyn ApprovalTokenVerifierPort>>,
    pub cloud_discovery_factory: Option<Arc<dyn CloudDiscoveryFactoryPort>>,
    pub aws_sso_auth: Option<Option<Arc<dyn AwsSsoAuthPort>>>,
    pub cloud_governance: Option<Option<Arc<dyn CloudGovernancePort>>>,
    pub aws_profiles: Option<Arc<dyn AwsProfileDiscoveryPort>>,
    pub workspace_iac_reader: Option<Arc<dyn WorkspaceIacReader>>,
    pub workspace_iac_writer: Option<Arc<dyn WorkspaceIacWriter>>,
    pub workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
    pub watermark: Option<Option<Arc<dyn WorkspaceWatermarkPort>>>,
    pub cloud_pricing: Option<Option<Arc<dyn CloudPricingPort>>>,
    pub cloud_pricing_factory: Option<Option<Arc<dyn CloudPricingFactoryPort>>>,
    pub pricing_bulk_sync: Option<Option<Arc<dyn PricingBulkSyncPort>>>,
    pub pricing_quote_cache: Option<Option<Arc<dyn PricingQuoteCachePort>>>,
    pub clock: Option<Arc<dyn ClockPort>>,
    pub cloud_logs: Option<Option<Arc<dyn CloudLogsPort>>>,
    pub secret_reader: Option<Arc<dyn SecretReader>>,
    pub secret_writer: Option<Arc<dyn SecretWriter>>,
    pub entropy: Option<Arc<dyn EntropySourcePort>>,
    pub layout_cache: Option<Arc<LruLayoutCache>>,
    pub endpoint_validator: Option<Arc<dyn EndpointUrlValidatorPort>>,
    pub workspace_files: Option<Option<Arc<dyn WorkspaceFileReadPort>>>,
    pub workspace_waivers: Option<Option<Arc<dyn WorkspaceWaiverPort>>>,
    pub runtime_descriptor_store: Option<Option<Arc<dyn WorkspaceRuntimeDescriptorPort>>>,
    pub catalog_archive_sync: Option<Option<Arc<dyn CatalogArchiveSyncPort>>>,
    pub ministack_sandbox: Option<Option<Arc<dyn MiniStackSandboxPort>>>,
    pub release_update: Option<Option<Arc<dyn ReleaseUpdatePort>>>,
}

impl std::fmt::Debug for AppServicePorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppServicePorts")
            .field("has_cloud_pricing", &self.cloud_pricing.is_some())
            .field("has_cloud_logs", &self.cloud_logs.is_some())
            .finish()
    }
}

impl std::fmt::Debug for AppServicePortOverrides {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppServicePortOverrides").finish()
    }
}

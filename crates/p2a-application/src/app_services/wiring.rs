//! Aggregate application service containers (`AppServices` & pure core `PureAppServices`) (`S2-2`, `P0-6`, `P1-3`).
//!
//! `AppServices` is constructed ONCE at the composition root (`p2a-infrastructure::AppContainer`)
//! and exposes narrow, cohesive domain facades (`DocumentCommands`, `DocumentQueries`, `PageCommands`,
//! `VersionHistoryFacade`, `ProposalWorkflowFacade`, `AiArchitectFacade`, `RenderExportFacade`,
//! `GovernanceDriftFacade`, `CloudPricingFacade`, `AuthModelFacade`, `WorkspacePolicyFacade`)
//! while keeping ALL raw persistence, policy, verifier, secret, entropy, and network ports `pub(crate)`.

use std::sync::Arc;

use p2a_ports::cloud::AwsProfileDiscoveryPort;
use p2a_ports::{
    ApprovalTokenVerifierPort, AuditLogPort, AwsSsoAuthPort, CatalogArchiveSyncPort,
    ChatHistoryRepository, ClockPort, CloudDiscoveryFactoryPort, CloudGovernancePort,
    CloudLogsPort, CloudPricingFactoryPort, CloudPricingPort, DocumentReadPort, DocumentWritePort,
    DriftIntentRepository, EndpointUrlValidatorPort, EntropySourcePort, FixedClock,
    HistoryCursorPort, MiniStackSandboxPort, PolicyPort, PricingBulkSyncPort,
    PricingQuoteCachePort, ProposalLifecyclePort, ProposalQueryPort, ReleaseUpdatePort,
    RuntimeRunStore, SecretReader, SecretWriter, VersionSnapshotPort, WorkspaceFileReadPort,
    WorkspaceIacReader, WorkspaceIacWriter, WorkspaceLeasePort, WorkspaceRuntimeDescriptorPort,
    WorkspaceWaiverPort, WorkspaceWatermarkPort,
};
use p2a_schema::ArchitectureDocument;

use super::ports_bundle::{
    AppServicePortOverrides, AppServicePorts, UnconfiguredEndpointValidator,
};
use crate::ai_service::approval_tokens::ApprovalTokenService;
use crate::ai_service::model_profile::ModelProfileService;
use crate::catalog_service::CatalogService;
use crate::catalog_service::ValidationService;
use crate::governance_service::ArchitectureGovernanceService;
use crate::pricing_service::PricingService;
use crate::render_export::iac_service::IacService;
use crate::render_export::simulation_service::SimulationService;
use crate::render_export::LruLayoutCache;
use crate::runtime_runs::drift_sync::DriftCoordinatorConfig;
use crate::runtime_runs::ProposalServiceConfig;
use crate::workspace_policy::audit_trail::{AuditSequenceCounter, AuditTrailService};
use crate::workspace_service::sample_service::SampleDocumentService;
use crate::ApplicationError;

/// Shared application service registry constructed ONCE per runtime container (`S2-2`, `P1-3`).
///
/// Raw infrastructure ports (`doc_reads`, `doc_writes`, `versions`, `audit`, `policy`,
/// `approval_verifier`, `secret_reader`, `secret_writer`, `workspace_lease`, `entropy`,
/// `endpoint_validator`, `workspace_*`) stay strictly `pub(crate)`. Inbound callers interact
/// through the 11 narrow domain facades (`document_commands()`, `document_queries()`,
/// `page_commands()`, `version_history()`, `proposal_workflow()`, `ai_architect()`,
/// `render_export()`, `governance_drift()`, `cloud_pricing()`, `auth_model()`, `workspace_policy()`).
#[derive(Clone)]
pub struct AppServices {
    pub catalog: Arc<CatalogService>,
    pub validator: Arc<ValidationService>,
    pub iac: Arc<IacService>,
    pub simulation: Arc<SimulationService>,
    pub governance: ArchitectureGovernanceService,
    pub pricing: PricingService,
    pub samples: Arc<SampleDocumentService>,
    pub models: Arc<ModelProfileService>,
    pub(crate) run_store: Arc<dyn RuntimeRunStore>,
    pub(crate) proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
    pub(crate) proposal_queries: Arc<dyn ProposalQueryPort>,
    pub(crate) drift_intents: Option<Arc<dyn DriftIntentRepository>>,
    pub(crate) doc_reads: Arc<dyn DocumentReadPort>,
    pub(crate) doc_writes: Arc<dyn DocumentWritePort>,
    pub(crate) history_cursor: Arc<dyn HistoryCursorPort>,
    pub(crate) versions: Arc<dyn VersionSnapshotPort>,
    pub(crate) audit: Arc<dyn AuditLogPort>,
    pub(crate) chat_history: Arc<dyn ChatHistoryRepository>,
    pub(crate) policy: Arc<dyn PolicyPort>,
    pub(crate) approval_verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub(crate) cloud_discovery_factory: Arc<dyn CloudDiscoveryFactoryPort>,
    pub(crate) aws_sso_auth: Option<Arc<dyn AwsSsoAuthPort>>,
    pub(crate) cloud_governance: Option<Arc<dyn CloudGovernancePort>>,
    pub(crate) aws_profiles: Arc<dyn AwsProfileDiscoveryPort>,
    pub(crate) workspace_iac_reader: Arc<dyn WorkspaceIacReader>,
    pub(crate) workspace_iac_writer: Arc<dyn WorkspaceIacWriter>,
    pub(crate) workspace_lease: Arc<dyn WorkspaceLeasePort>,
    pub(crate) watermark: Option<Arc<dyn WorkspaceWatermarkPort>>,
    pub(crate) cloud_pricing: Option<Arc<dyn CloudPricingPort>>,
    pub(crate) cloud_pricing_factory: Option<Arc<dyn CloudPricingFactoryPort>>,
    pub(crate) pricing_bulk_sync: Option<Arc<dyn PricingBulkSyncPort>>,
    pub(crate) pricing_quote_cache: Option<Arc<dyn PricingQuoteCachePort>>,
    pub(crate) clock: Arc<dyn ClockPort>,
    pub(crate) cloud_logs: Option<Arc<dyn CloudLogsPort>>,
    pub(crate) secret_reader: Arc<dyn SecretReader>,
    pub(crate) secret_writer: Arc<dyn SecretWriter>,
    pub(crate) entropy: Arc<dyn EntropySourcePort>,
    pub(crate) layout_cache: Arc<LruLayoutCache>,
    pub(crate) audit_seq: Arc<AuditSequenceCounter>,
    pub(crate) audit_trail: Arc<AuditTrailService>,
    pub(crate) approval_tokens: Arc<ApprovalTokenService>,
    pub(crate) endpoint_validator: Arc<dyn EndpointUrlValidatorPort>,
    pub(crate) workspace_files: Option<Arc<dyn WorkspaceFileReadPort>>,
    pub(crate) workspace_waivers: Option<Arc<dyn WorkspaceWaiverPort>>,
    pub(crate) runtime_descriptor_store: Option<Arc<dyn WorkspaceRuntimeDescriptorPort>>,
    pub(crate) catalog_archive_sync: Option<Arc<dyn CatalogArchiveSyncPort>>,
    pub(crate) ministack_sandbox: Option<Arc<dyn MiniStackSandboxPort>>,
    pub(crate) release_update: Option<Arc<dyn ReleaseUpdatePort>>,
}

impl std::fmt::Debug for AppServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppServices")
            .field("catalog", &self.catalog)
            .field("iac", &self.iac)
            .field("has_cloud_pricing", &self.cloud_pricing.is_some())
            .field("has_cloud_logs", &self.cloud_logs.is_some())
            .field("has_workspace_files", &self.workspace_files.is_some())
            .finish()
    }
}

impl AppServices {
    /// Constructs `AppServices` from a complete set of outbound adapters / ports.
    pub fn from_ports(ports: AppServicePorts) -> Self {
        let audit_seq = Arc::new(AuditSequenceCounter::new());
        let audit_trail = Arc::new(AuditTrailService::new(
            Arc::clone(&ports.audit),
            Arc::clone(&ports.entropy),
        ));
        let approval_tokens = Arc::new(ApprovalTokenService::new(
            Arc::clone(&ports.approval_verifier),
            Arc::clone(&ports.entropy),
        ));
        Self {
            catalog: ports.catalog,
            validator: ports.validator,
            iac: ports.iac,
            simulation: ports.simulation,
            governance: ports.governance,
            pricing: ports.pricing,
            samples: ports.samples,
            models: ports.models,
            run_store: ports.run_store,
            proposal_lifecycle: ports.proposal_lifecycle,
            proposal_queries: ports.proposal_queries,
            drift_intents: ports.drift_intents,
            doc_reads: ports.doc_reads,
            doc_writes: ports.doc_writes,
            history_cursor: ports.history_cursor,
            versions: ports.versions,
            audit: ports.audit,
            chat_history: ports.chat_history,
            policy: ports.policy,
            approval_verifier: ports.approval_verifier,
            cloud_discovery_factory: ports.cloud_discovery_factory,
            aws_sso_auth: None,
            cloud_governance: ports.cloud_governance,
            aws_profiles: ports.aws_profiles,
            workspace_iac_reader: ports.workspace_iac_reader,
            workspace_iac_writer: ports.workspace_iac_writer,
            workspace_lease: ports.workspace_lease,
            watermark: ports.watermark,
            cloud_pricing: ports.cloud_pricing,
            cloud_pricing_factory: None,
            pricing_bulk_sync: None,
            pricing_quote_cache: None,
            clock: Arc::new(FixedClock::zero()),
            cloud_logs: ports.cloud_logs,
            secret_reader: ports.secret_reader,
            secret_writer: ports.secret_writer,
            entropy: ports.entropy,
            layout_cache: Arc::new(LruLayoutCache::new()),
            audit_seq,
            audit_trail,
            approval_tokens,
            endpoint_validator: Arc::new(UnconfiguredEndpointValidator),
            workspace_files: None,
            workspace_waivers: None,
            runtime_descriptor_store: None,
            catalog_archive_sync: None,
            ministack_sandbox: None,
            release_update: None,
        }
    }

    /// Clones `AppServices` while applying selective port overrides (container / test helper).
    pub fn with_port_overrides(&self, overrides: AppServicePortOverrides) -> Self {
        let audit = overrides.audit.unwrap_or_else(|| Arc::clone(&self.audit));
        let entropy = overrides
            .entropy
            .unwrap_or_else(|| Arc::clone(&self.entropy));
        let approval_verifier = overrides
            .approval_verifier
            .unwrap_or_else(|| Arc::clone(&self.approval_verifier));
        let versions = overrides
            .versions
            .unwrap_or_else(|| Arc::clone(&self.versions));
        let doc_reads = overrides
            .doc_reads
            .unwrap_or_else(|| Arc::clone(&self.doc_reads));
        let doc_writes = overrides
            .doc_writes
            .unwrap_or_else(|| Arc::clone(&self.doc_writes));
        let history_cursor = overrides
            .history_cursor
            .unwrap_or_else(|| Arc::clone(&self.history_cursor));
        let policy = overrides.policy.unwrap_or_else(|| Arc::clone(&self.policy));
        let catalog = overrides
            .catalog
            .unwrap_or_else(|| Arc::clone(&self.catalog));
        let workspace_lease = overrides
            .workspace_lease
            .unwrap_or_else(|| Arc::clone(&self.workspace_lease));

        let audit_trail = Arc::new(AuditTrailService::new(
            Arc::clone(&audit),
            Arc::clone(&entropy),
        ));
        let approval_tokens = Arc::new(ApprovalTokenService::new(
            Arc::clone(&approval_verifier),
            Arc::clone(&entropy),
        ));
        let run_store = overrides
            .run_store
            .unwrap_or_else(|| Arc::clone(&self.run_store));
        let proposal_lifecycle = overrides
            .proposal_lifecycle
            .unwrap_or_else(|| Arc::clone(&self.proposal_lifecycle));
        let proposal_queries = overrides
            .proposal_queries
            .unwrap_or_else(|| Arc::clone(&self.proposal_queries));
        let drift_intents = overrides
            .drift_intents
            .unwrap_or_else(|| self.drift_intents.clone());
        let audit_seq = Arc::clone(&self.audit_seq);

        Self {
            catalog,
            validator: overrides
                .validator
                .unwrap_or_else(|| Arc::clone(&self.validator)),
            iac: overrides.iac.unwrap_or_else(|| Arc::clone(&self.iac)),
            simulation: overrides
                .simulation
                .unwrap_or_else(|| Arc::clone(&self.simulation)),
            governance: self.governance,
            pricing: self.pricing,
            samples: overrides
                .samples
                .unwrap_or_else(|| Arc::clone(&self.samples)),
            models: overrides.models.unwrap_or_else(|| Arc::clone(&self.models)),
            run_store,
            proposal_lifecycle,
            proposal_queries,
            drift_intents,
            doc_reads,
            doc_writes,
            history_cursor,
            versions,
            audit,
            chat_history: overrides
                .chat_history
                .unwrap_or_else(|| Arc::clone(&self.chat_history)),
            policy,
            approval_verifier,
            cloud_discovery_factory: overrides
                .cloud_discovery_factory
                .unwrap_or_else(|| Arc::clone(&self.cloud_discovery_factory)),
            aws_sso_auth: overrides
                .aws_sso_auth
                .unwrap_or_else(|| self.aws_sso_auth.clone()),
            cloud_governance: overrides
                .cloud_governance
                .unwrap_or_else(|| self.cloud_governance.clone()),
            aws_profiles: overrides
                .aws_profiles
                .unwrap_or_else(|| Arc::clone(&self.aws_profiles)),
            workspace_iac_reader: overrides
                .workspace_iac_reader
                .unwrap_or_else(|| Arc::clone(&self.workspace_iac_reader)),
            workspace_iac_writer: overrides
                .workspace_iac_writer
                .unwrap_or_else(|| Arc::clone(&self.workspace_iac_writer)),
            workspace_lease,
            watermark: overrides
                .watermark
                .unwrap_or_else(|| self.watermark.clone()),
            cloud_pricing: overrides
                .cloud_pricing
                .unwrap_or_else(|| self.cloud_pricing.clone()),
            cloud_pricing_factory: overrides
                .cloud_pricing_factory
                .unwrap_or_else(|| self.cloud_pricing_factory.clone()),
            pricing_bulk_sync: overrides
                .pricing_bulk_sync
                .unwrap_or_else(|| self.pricing_bulk_sync.clone()),
            pricing_quote_cache: overrides
                .pricing_quote_cache
                .unwrap_or_else(|| self.pricing_quote_cache.clone()),
            clock: overrides.clock.unwrap_or_else(|| Arc::clone(&self.clock)),
            cloud_logs: overrides
                .cloud_logs
                .unwrap_or_else(|| self.cloud_logs.clone()),
            secret_reader: overrides
                .secret_reader
                .unwrap_or_else(|| Arc::clone(&self.secret_reader)),
            secret_writer: overrides
                .secret_writer
                .unwrap_or_else(|| Arc::clone(&self.secret_writer)),
            entropy,
            layout_cache: overrides
                .layout_cache
                .unwrap_or_else(|| Arc::clone(&self.layout_cache)),
            audit_seq,
            audit_trail,
            approval_tokens,
            endpoint_validator: overrides
                .endpoint_validator
                .unwrap_or_else(|| Arc::clone(&self.endpoint_validator)),
            workspace_files: overrides
                .workspace_files
                .unwrap_or_else(|| self.workspace_files.clone()),
            workspace_waivers: overrides
                .workspace_waivers
                .unwrap_or_else(|| self.workspace_waivers.clone()),
            runtime_descriptor_store: overrides
                .runtime_descriptor_store
                .unwrap_or_else(|| self.runtime_descriptor_store.clone()),
            catalog_archive_sync: overrides
                .catalog_archive_sync
                .unwrap_or_else(|| self.catalog_archive_sync.clone()),
            ministack_sandbox: overrides
                .ministack_sandbox
                .unwrap_or_else(|| self.ministack_sandbox.clone()),
            release_update: overrides
                .release_update
                .unwrap_or_else(|| self.release_update.clone()),
        }
    }

    /// Test helper wrapping `self.versions` (used by `version_diff_wlp7_tests` & server tests).
    pub fn with_wrapped_versions(
        &self,
        wrap: impl FnOnce(Arc<dyn VersionSnapshotPort>) -> Arc<dyn VersionSnapshotPort>,
    ) -> Self {
        let wrapped = wrap(Arc::clone(&self.versions));
        self.with_port_overrides(AppServicePortOverrides {
            versions: Some(wrapped),
            ..Default::default()
        })
    }

    pub(crate) fn proposal_config(&self) -> ProposalServiceConfig {
        ProposalServiceConfig {
            run_store: Arc::clone(&self.run_store),
            proposal_lifecycle: Arc::clone(&self.proposal_lifecycle),
            proposal_queries: Arc::clone(&self.proposal_queries),
            doc_reads: Arc::clone(&self.doc_reads),
            doc_writes: Arc::clone(&self.doc_writes),
            history_cursor: Arc::clone(&self.history_cursor),
            versions: Arc::clone(&self.versions),
            audit: Arc::clone(&self.audit),
            policy: Arc::clone(&self.policy),
            verifier: Arc::clone(&self.approval_verifier),
            catalog: Arc::clone(&self.catalog),
            entropy: Arc::clone(&self.entropy),
            audit_seq: Arc::clone(&self.audit_seq),
            drift_intents: self.drift_intents.clone(),
            workspace_lease: Some(Arc::clone(&self.workspace_lease)),
        }
    }

    pub(crate) fn drift_config(&self) -> DriftCoordinatorConfig<'_> {
        DriftCoordinatorConfig {
            proposal_lifecycle: self.proposal_lifecycle.as_ref(),
            doc_reads: self.doc_reads.as_ref(),
            doc_writes: self.doc_writes.as_ref(),
            history_cursor: self.history_cursor.as_ref(),
            versions: self.versions.as_ref(),
            audit: self.audit.as_ref(),
            policy: self.policy.as_ref(),
            verifier: self.approval_verifier.as_ref(),
            catalog: &self.catalog,
            drift_intents: self.drift_intents.as_deref(),
            entropy: self.entropy.as_ref(),
            audit_seq: &self.audit_seq,
            workspace_lease: Some(self.workspace_lease.as_ref()),
        }
    }

    /// Test helper seeding raw persisted document without Edit Gate or validation (`WLP-*`).
    pub fn seed_raw_document_for_test(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        _updated_at_epoch_secs: u64,
    ) -> Result<p2a_ports::DocumentSummary, ApplicationError> {
        self.doc_writes
            .commit_atomic(doc, expected_revision, None, None, None)
            .map_err(ApplicationError::Port)
    }
}

/// Normalizes supported discovery target aliases (`aws` -> `aws-live`, `mock` -> `mock`, etc.).
pub fn canonicalize_discovery_target(raw: Option<&str>) -> Result<&'static str, ApplicationError> {
    match raw.unwrap_or("mock").trim().to_ascii_lowercase().as_str() {
        "aws" | "aws-live" => Ok("aws-live"),
        "mock" | "aws-mock" | "" => Ok("mock"),
        "ministack" => Ok("ministack"),
        "ministack-live" => Ok("ministack-live"),
        other => Err(ApplicationError::InvalidInput {
            code: "INVALID_TARGET",
            message: format!("unsupported discovery target '{other}'"),
        }),
    }
}

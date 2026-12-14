//! Service container structs, catalog/repository wiring, and discovery endpoint guards.

use std::sync::Arc;

use p2a_ports::cloud::AwsProfileDiscoveryPort;
use p2a_ports::{
    ApprovalTokenVerifierPort, AuditLogPort, ChatHistoryRepository, CloudDiscoveryFactoryPort,
    CloudPricingPort, DocumentRepository, DocumentSummary, EntropySourcePort, PolicyPort,
    SecretStore, VersionRepository, WorkspaceIacFilePort, WorkspaceLeasePort,
    WorkspaceWatermarkPort,
};
use p2a_schema::ArchitectureDocument;

use crate::catalog_service::CatalogService;
use crate::governance_service::ArchitectureGovernanceService;
use crate::iac_service::IacService;
use crate::model_profile_service::ModelProfileService;
use crate::pricing_service::PricingService;
use crate::runtime_run_service::RuntimeRunService;
use crate::sample_service::SampleDocumentService;
use crate::simulation_service::SimulationService;
use crate::validation_service::ValidationService;
use crate::workspace_service::WorkspaceDocumentService;
use crate::ApplicationError;

/// Pure, zero-persistence, zero-network application facade for offline execution and pure tests.
#[derive(Debug, Clone)]
pub struct PureAppServices {
    pub catalog: Arc<CatalogService>,
    pub validator: Arc<ValidationService>,
    pub iac: Arc<IacService>,
    pub simulation: Arc<SimulationService>,
    pub governance: ArchitectureGovernanceService,
    pub pricing: PricingService,
    pub samples: Arc<SampleDocumentService>,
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
        }
    }
}

/// Full dependency bundle assembled at the single composition root (`p2a-infrastructure::AppContainer`)
/// to construct [`AppServices`] via [`AppServices::from_ports`].
pub struct AppServicePorts {
    pub catalog: Arc<CatalogService>,
    pub validator: Arc<ValidationService>,
    pub iac: Arc<IacService>,
    pub simulation: Arc<SimulationService>,
    pub governance: ArchitectureGovernanceService,
    pub pricing: PricingService,
    pub samples: Arc<SampleDocumentService>,
    pub models: Arc<ModelProfileService>,
    pub runtime_runs: Arc<RuntimeRunService>,
    pub docs: Arc<dyn DocumentRepository>,
    pub versions: Arc<dyn VersionRepository>,
    pub audit: Arc<dyn AuditLogPort>,
    pub chat_history: Arc<dyn ChatHistoryRepository>,
    pub policy: Arc<dyn PolicyPort>,
    pub approval_verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub cloud_discovery_factory: Arc<dyn CloudDiscoveryFactoryPort>,
    pub aws_profiles: Arc<dyn AwsProfileDiscoveryPort>,
    pub workspace_iac: Arc<dyn WorkspaceIacFilePort>,
    pub workspace_lease: Arc<dyn WorkspaceLeasePort>,
    pub watermark: Option<Arc<dyn WorkspaceWatermarkPort>>,
    pub cloud_pricing: Option<Arc<dyn CloudPricingPort>>,
    pub secret_store: Arc<dyn SecretStore>,
    pub entropy: Arc<dyn EntropySourcePort>,
}

/// Test-only write-only override bundle for constructing modified [`AppServices`] instances
/// from an existing container without exposing raw port fields publicly.
#[doc(hidden)]
#[derive(Default)]
pub struct AppServicePortOverrides {
    pub catalog: Option<Arc<CatalogService>>,
    pub validator: Option<Arc<ValidationService>>,
    pub iac: Option<Arc<IacService>>,
    pub simulation: Option<Arc<SimulationService>>,
    pub samples: Option<Arc<SampleDocumentService>>,
    pub models: Option<Arc<ModelProfileService>>,
    pub runtime_runs: Option<Arc<RuntimeRunService>>,
    pub docs: Option<Arc<dyn DocumentRepository>>,
    pub versions: Option<Arc<dyn VersionRepository>>,
    pub audit: Option<Arc<dyn AuditLogPort>>,
    pub chat_history: Option<Arc<dyn ChatHistoryRepository>>,
    pub policy: Option<Arc<dyn PolicyPort>>,
    pub approval_verifier: Option<Arc<dyn ApprovalTokenVerifierPort>>,
    pub cloud_discovery_factory: Option<Arc<dyn CloudDiscoveryFactoryPort>>,
    pub aws_profiles: Option<Arc<dyn AwsProfileDiscoveryPort>>,
    pub workspace_iac: Option<Arc<dyn WorkspaceIacFilePort>>,
    pub workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
    pub watermark: Option<Option<Arc<dyn WorkspaceWatermarkPort>>>,
    pub cloud_pricing: Option<Option<Arc<dyn CloudPricingPort>>>,
    pub secret_store: Option<Arc<dyn SecretStore>>,
    pub entropy: Option<Arc<dyn EntropySourcePort>>,
}

impl std::fmt::Debug for AppServicePorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppServicePorts")
            .field("has_cloud_pricing", &self.cloud_pricing.is_some())
            .finish()
    }
}

impl std::fmt::Debug for AppServicePortOverrides {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppServicePortOverrides").finish()
    }
}

/// Complete Hexagonal application service container assembled at the composition root (`AppContainer`).
///
/// Raw outbound/persistence ports are `pub(crate)` (`F-R17-08`): inbound crates (`apps/*`) interact
/// strictly through use-case facade methods on `AppServices`, `models`, `runtime_runs`, and `workspace()`.
pub struct AppServices {
    pub catalog: Arc<CatalogService>,
    pub validator: Arc<ValidationService>,
    pub iac: Arc<IacService>,
    pub simulation: Arc<SimulationService>,
    pub governance: ArchitectureGovernanceService,
    pub pricing: PricingService,
    pub samples: Arc<SampleDocumentService>,
    pub models: Arc<ModelProfileService>,
    pub runtime_runs: Arc<RuntimeRunService>,
    pub(crate) docs: Arc<dyn DocumentRepository>,
    pub(crate) versions: Arc<dyn VersionRepository>,
    pub(crate) audit: Arc<dyn AuditLogPort>,
    pub(crate) chat_history: Arc<dyn ChatHistoryRepository>,
    pub(crate) policy: Arc<dyn PolicyPort>,
    pub(crate) approval_verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub(crate) cloud_discovery_factory: Arc<dyn CloudDiscoveryFactoryPort>,
    pub(crate) aws_profiles: Arc<dyn AwsProfileDiscoveryPort>,
    pub(crate) workspace_iac: Arc<dyn WorkspaceIacFilePort>,
    pub(crate) workspace_lease: Arc<dyn WorkspaceLeasePort>,
    pub(crate) watermark: Option<Arc<dyn WorkspaceWatermarkPort>>,
    pub(crate) cloud_pricing: Option<Arc<dyn CloudPricingPort>>,
    pub(crate) secret_store: Arc<dyn SecretStore>,
    pub(crate) entropy: Arc<dyn EntropySourcePort>,
}

impl std::fmt::Debug for AppServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppServices")
            .field("catalog", &self.catalog)
            .field("iac", &self.iac)
            .field("has_cloud_pricing", &self.cloud_pricing.is_some())
            .finish()
    }
}

impl AppServices {
    /// Assembles [`AppServices`] from its complete port bundle (composition root & test setups only).
    pub fn from_ports(ports: AppServicePorts) -> Self {
        Self {
            catalog: ports.catalog,
            validator: ports.validator,
            iac: ports.iac,
            simulation: ports.simulation,
            governance: ports.governance,
            pricing: ports.pricing,
            samples: ports.samples,
            models: ports.models,
            runtime_runs: ports.runtime_runs,
            docs: ports.docs,
            versions: ports.versions,
            audit: ports.audit,
            chat_history: ports.chat_history,
            policy: ports.policy,
            approval_verifier: ports.approval_verifier,
            cloud_discovery_factory: ports.cloud_discovery_factory,
            aws_profiles: ports.aws_profiles,
            workspace_iac: ports.workspace_iac,
            workspace_lease: ports.workspace_lease,
            watermark: ports.watermark,
            cloud_pricing: ports.cloud_pricing,
            secret_store: ports.secret_store,
            entropy: ports.entropy,
        }
    }

    /// Clones this service container with selective port overrides (test setups only).
    #[doc(hidden)]
    pub fn with_port_overrides(&self, overrides: AppServicePortOverrides) -> Self {
        Self {
            catalog: overrides
                .catalog
                .unwrap_or_else(|| Arc::clone(&self.catalog)),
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
            runtime_runs: overrides
                .runtime_runs
                .unwrap_or_else(|| Arc::clone(&self.runtime_runs)),
            docs: overrides.docs.unwrap_or_else(|| Arc::clone(&self.docs)),
            versions: overrides
                .versions
                .unwrap_or_else(|| Arc::clone(&self.versions)),
            audit: overrides.audit.unwrap_or_else(|| Arc::clone(&self.audit)),
            chat_history: overrides
                .chat_history
                .unwrap_or_else(|| Arc::clone(&self.chat_history)),
            policy: overrides.policy.unwrap_or_else(|| Arc::clone(&self.policy)),
            approval_verifier: overrides
                .approval_verifier
                .unwrap_or_else(|| Arc::clone(&self.approval_verifier)),
            cloud_discovery_factory: overrides
                .cloud_discovery_factory
                .unwrap_or_else(|| Arc::clone(&self.cloud_discovery_factory)),
            aws_profiles: overrides
                .aws_profiles
                .unwrap_or_else(|| Arc::clone(&self.aws_profiles)),
            workspace_iac: overrides
                .workspace_iac
                .unwrap_or_else(|| Arc::clone(&self.workspace_iac)),
            workspace_lease: overrides
                .workspace_lease
                .unwrap_or_else(|| Arc::clone(&self.workspace_lease)),
            watermark: overrides
                .watermark
                .unwrap_or_else(|| self.watermark.clone()),
            cloud_pricing: overrides
                .cloud_pricing
                .unwrap_or_else(|| self.cloud_pricing.clone()),
            secret_store: overrides
                .secret_store
                .unwrap_or_else(|| Arc::clone(&self.secret_store)),
            entropy: overrides
                .entropy
                .unwrap_or_else(|| Arc::clone(&self.entropy)),
        }
    }

    /// Clones this service container with a wrapped `VersionRepository` (test setups only).
    #[doc(hidden)]
    pub fn with_wrapped_versions(
        &self,
        wrap: impl FnOnce(Arc<dyn VersionRepository>) -> Arc<dyn VersionRepository>,
    ) -> Self {
        let wrapped = wrap(Arc::clone(&self.versions));
        self.with_port_overrides(AppServicePortOverrides {
            versions: Some(wrapped),
            ..Default::default()
        })
    }

    /// Seeds a raw document directly into `DocumentRepository` bypassing validation (test setups only).
    #[doc(hidden)]
    pub fn seed_raw_document_for_test(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, ApplicationError> {
        self.docs
            .save_document(expected_revision, doc, now_epoch_secs)
            .map_err(ApplicationError::Port)
    }

    /// Returns a `WorkspaceDocumentService` view wired to the active repositories, policy, entropy & lease.
    pub fn workspace(&self) -> WorkspaceDocumentService<'_> {
        WorkspaceDocumentService::new(
            self.docs.as_ref(),
            self.versions.as_ref(),
            self.audit.as_ref(),
            self.policy.as_ref(),
            self.entropy.as_ref(),
        )
        .with_workspace_lease(self.workspace_lease.as_ref())
    }

    /// Returns a `PureAppServices` projection sharing the exact same live `Arc<CatalogService>`.
    pub fn pure(&self) -> PureAppServices {
        PureAppServices {
            catalog: Arc::clone(&self.catalog),
            validator: Arc::clone(&self.validator),
            iac: Arc::clone(&self.iac),
            simulation: Arc::clone(&self.simulation),
            governance: self.governance,
            pricing: self.pricing,
            samples: Arc::clone(&self.samples),
        }
    }
}

/// Canonicalizes a discovery target name (`"aws"`/`"aws-live"` -> `"aws-live"`, etc.).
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

/// Validates that a MiniStack endpoint targets loopback `http://` (`127.0.0.1`, `localhost`, `[::1]`).
pub fn validate_loopback_http_endpoint(raw: &str) -> Result<String, ApplicationError> {
    let bad = |m: &str| ApplicationError::InvalidInput {
        code: "INVALID_URL",
        message: m.to_string(),
    };
    let deny = |m: &str| {
        ApplicationError::Security(p2a_security_core::SecurityError::new("POLICY_DENIED", m))
    };
    let t = raw.trim();
    if t.is_empty() || t.bytes().any(|b| b < 0x20 || b == 0x7f) || t.contains(' ') {
        return Err(bad("invalid ministack_endpoint URL"));
    }
    let rest = t.strip_prefix("http://").ok_or_else(|| {
        if t.contains("://") {
            deny("ministack_endpoint must use loopback http://")
        } else {
            bad("ministack_endpoint must start with http://")
        }
    })?;
    let auth = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if auth.is_empty() {
        return Err(bad("ministack_endpoint host is empty"));
    }
    if auth.contains('@') {
        return Err(deny("userinfo is forbidden in ministack_endpoint"));
    }
    let valid_port = |p: &str| p.parse::<u16>().ok().is_some_and(|n| n > 0);
    let is_loopback = if let Some(after) = auth.strip_prefix("[::1]") {
        if !after.is_empty() && !after.strip_prefix(':').is_some_and(valid_port) {
            return Err(bad("invalid port"));
        }
        true
    } else if auth.starts_with('[') {
        if !auth.contains(']') {
            return Err(bad("malformed IPv6 host"));
        }
        false
    } else {
        let (h, p) = auth
            .split_once(':')
            .map_or((auth, None), |(h, p)| (h, Some(p)));
        if h.is_empty() {
            return Err(bad("ministack_endpoint host is empty"));
        }
        if p.is_some_and(|s| !valid_port(s)) {
            return Err(bad("invalid port"));
        }
        matches!(h.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost")
    };
    if !is_loopback {
        return Err(deny(
            "ministack_endpoint must target 127.0.0.1, localhost, or [::1]",
        ));
    }
    Ok(t.to_string())
}

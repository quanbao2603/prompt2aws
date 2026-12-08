//! Service container structs, catalog/repository wiring, and discovery endpoint guards.

use std::sync::Arc;

use p2a_ports::cloud::AwsProfileDiscoveryPort;
use p2a_ports::{
    ApprovalTokenVerifierPort, AuditLogPort, ChatHistoryRepository, CloudDiscoveryFactoryPort,
    CloudPricingPort, DocumentRepository, EntropySourcePort, PolicyPort, SecretStore,
    VersionRepository, WorkspaceIacFilePort, WorkspaceLeasePort,
};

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

/// Complete Hexagonal application service container assembled at the composition root (`AppContainer`).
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
    pub cloud_pricing: Option<Arc<dyn CloudPricingPort>>,
    pub secret_store: Arc<dyn SecretStore>,
    pub entropy: Arc<dyn EntropySourcePort>,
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

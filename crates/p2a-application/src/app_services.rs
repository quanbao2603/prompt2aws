//! Aggregate application service containers (`AppServices` & WASM-safe `PureAppServices`) (`P0-6`, `P1-3`).
//!
//! `AppServices` is constructed ONCE at the composition root (`p2a-infrastructure::AppContainer`)
//! and injected into inbound entrypoints (Server, CLI, MCP, Desktop) so handlers never import
//! concrete outbound adapters or persistence types directly.
//! `PureAppServices` provides the zero-persistence, zero-network subset for `p2a-wasm` and pure tests.

use std::sync::Arc;

use p2a_ai::AiProgressSink;
use p2a_export::{DrawioImportOptions, NoIconAssets};
use p2a_ports::cloud::AwsProfileDiscoveryPort;
use p2a_ports::{
    AiProviderPort, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort,
    CancellationCheck, ChatHistoryRepository, CloudDiscoveryFactoryPort,
    CloudDiscoveryTargetRequest, CloudPricingPort, DiscoveryRequest, DocumentRepository,
    DocumentVersionSummary, PolicyPort, SecretStore, VersionRepository, WorkspaceIacFileEntry,
    WorkspaceIacFilePort, MAX_IAC_DIR_DEPTH, MAX_IAC_LIST_FILES,
};
use p2a_schema::ArchitectureDocument;
use p2a_validator::ValidatorOptions;

use crate::ai_service::{
    AiArchitectureService, AiProposalPreview, AskArchitectureRequest, AskArchitectureResponse,
    CommitProposalResult, GenerateTopologyRequest, PatchTopologyRequest,
};
use crate::catalog_service::CatalogService;
use crate::cloud_service::{CloudDiscoveryService, DiscoveryPreview};
use crate::drift_sync::{
    DriftComparePathOutcome, DriftComparePathRequest, DriftSyncApplyOutcome, DriftSyncApplyRequest,
};
use crate::governance_service::{ArchitectureGovernanceService, IacImportPreviewBundle};
use crate::iac_service::IacService;
use crate::model_profile_service::ModelProfileService;
use crate::pricing_service::PricingService;
use crate::runtime_run_service::RuntimeRunService;
use crate::sample_service::SampleDocumentService;
use crate::simulation_service::SimulationService;
use crate::validation_service::ValidationService;
use crate::workspace_service::{
    AddElementRequest, AddElementResult, AutoLayoutRequest, AutoLayoutResult,
    MoveNodeParentRequest, MoveNodeParentResult, WorkspaceDocumentService,
};
use crate::{
    ApplicationError, DocumentExportRequest, DocumentExportResult, ExportArchitectureRequest,
    ExportArchitectureResult, ExportArchitectureService, ImportArchitectureResult,
    ImportArchitectureService, LayoutService, RenderArchitectureRequest, RenderArchitectureResult,
};

/// Pure, zero-persistence, zero-network application facade for `p2a-wasm` and offline tests.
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

    /// Validates and lays out `doc` against the live catalog snapshot with cooperative cancellation.
    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        LayoutService::new(&snap).render_architecture_cancellable(doc, request, cancel)
    }

    /// Validates, lays out, and exports `doc` in pure metadata-only mode (`NoIconAssets`).
    pub fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::new(&snap).export_cancellable(
            doc,
            request,
            &NoIconAssets,
            cancel,
        )
    }

    /// Exports `doc` as canonical YAML/JSON or multi-page Draw.io XML (`WLP-4`).
    pub fn export_document(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::new(&snap).export_document(doc, request, cancel)
    }

    /// Imports an IaC payload as a preview with best-effort multi-page layout (`WLP-4`).
    pub fn import_iac_preview_with_layout(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.governance.import_iac_preview_with_layout(
            &snap,
            source_kind,
            source_id,
            content,
            cancel,
        )
    }

    /// Imports a Draw.io XML payload as a non-mutating validated canonical preview.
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
    pub cloud_pricing: Option<Arc<dyn CloudPricingPort>>,
    pub secret_store: Arc<dyn SecretStore>,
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
    /// Returns a `WorkspaceDocumentService` view wired to the active repositories & policy.
    pub fn workspace(&self) -> WorkspaceDocumentService<'_> {
        WorkspaceDocumentService::new(
            self.docs.as_ref(),
            self.versions.as_ref(),
            self.audit.as_ref(),
            self.policy.as_ref(),
        )
    }

    /// Atomically adds a catalog service/resource node (with optional quick-connect edge) OR an
    /// AWS container, optionally pins ONLY the added element, and commits in 1 revision/version.
    pub fn add_element_atomic(
        &self,
        document_id: &str,
        req: &AddElementRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AddElementResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.workspace()
            .add_element_atomic(document_id, req, &snap, actor, now_epoch_secs, cancel)
    }

    /// Atomically adopts visually contained elements into their innermost AWS-scope-valid
    /// enclosing container, clears `layout_overrides`, and commits fresh layout in 1 revision.
    pub fn auto_layout_atomic(
        &self,
        document_id: &str,
        req: &AutoLayoutRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AutoLayoutResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.workspace()
            .auto_layout_atomic(document_id, req, &snap, actor, now_epoch_secs, cancel)
    }

    /// Atomically reparents a node into `new_parent_id` (or page root) with AWS scope + layout checks.
    pub fn move_node_parent_atomic(
        &self,
        document_id: &str,
        req: &MoveNodeParentRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<MoveNodeParentResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.workspace().move_node_parent_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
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

    /// Validates and lays out `doc` against the live `CatalogService` snapshot.
    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        LayoutService::new(&snap).render_architecture_cancellable(doc, request, cancel)
    }

    /// Validates, lays out, and exports `doc` using the live catalog snapshot and verified local icons.
    pub fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        let assets = self.catalog.icon_asset_provider();
        ExportArchitectureService::new(&snap).export_cancellable(doc, request, &assets, cancel)
    }

    /// Exports `doc` as canonical YAML/JSON or multi-page Draw.io XML (`WLP-4`).
    pub fn export_document(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::new(&snap).export_document(doc, request, cancel)
    }

    /// Imports an IaC payload as a preview with best-effort multi-page layout (`WLP-4`).
    pub fn import_iac_preview_with_layout(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.governance.import_iac_preview_with_layout(
            &snap,
            source_kind,
            source_id,
            content,
            cancel,
        )
    }

    /// Imports a Draw.io XML payload as a non-mutating validated canonical preview.
    pub fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        self.samples
            .import_drawio_preview(bytes, options, validator_options)
    }

    /// Generates an AI architecture preview using the live catalog snapshot (never auto-commits).
    pub async fn generate_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy.as_ref())
            .generate_topology_with_progress(provider, req, cancel, progress)
            .await
    }

    /// Generates an AI semantic patch preview against `base_doc` using the live catalog snapshot.
    pub async fn patch_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy.as_ref())
            .patch_topology_with_progress(provider, base_doc, req, cancel, progress)
            .await
    }

    /// Answers an architecture question read-only against a loaded `base_doc` (never mutates).
    pub async fn ask_architecture_question_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &AskArchitectureRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AskArchitectureResponse, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy.as_ref())
            .ask_question_with_progress(provider, base_doc, req, cancel, progress)
            .await
    }

    /// Loads `req.document_id` read-only and answers an architecture question (`WL-4`).
    pub async fn ask_architecture_question(
        &self,
        provider: &dyn AiProviderPort,
        req: &AskArchitectureRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AskArchitectureResponse, ApplicationError> {
        let doc = self
            .workspace()
            .open_document(&req.document_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "NOT_FOUND",
                message: format!("document '{}' not found", req.document_id),
            })?;
        self.ask_architecture_question_with_progress(provider, &doc, req, cancel, progress)
            .await
    }

    /// Signs an `ApprovalToken` for an AI proposal preview using the wired `ApprovalTokenVerifierPort`.
    pub fn issue_signed_ai_token(
        &self,
        preview: &AiProposalPreview,
        actor: ApprovalActor,
    ) -> Result<ApprovalToken, ApplicationError> {
        AiArchitectureService::issue_signed_approval_token(
            preview,
            actor,
            self.approval_verifier.as_ref(),
        )
    }

    /// Commits a human-approved AI proposal using the live catalog, CAS persistence, and HMAC verifier.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_approved_proposal(
        &self,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_revision: u64,
        expected_topology_fingerprint: String,
        actor: ApprovalActor,
        approval_token: Option<ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let snap = self.catalog.snapshot();
        let ai_svc = AiArchitectureService::new(&snap, self.policy.as_ref());
        self.workspace().commit_approved_proposal(
            &ai_svc,
            document_id,
            preview,
            expected_revision,
            expected_topology_fingerprint,
            actor,
            approval_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Runs read-only cloud/MiniStack/mock discovery via `CloudDiscoveryFactoryPort` and returns
    /// a validated, non-mutating `DiscoveryPreview` (`requires_approval = true`).
    pub async fn discover_cloud_preview(
        &self,
        target_req: &CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        existing_doc: Option<&ArchitectureDocument>,
        document_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        let adapter = self
            .cloud_discovery_factory
            .build_discovery(target_req)
            .map_err(ApplicationError::Port)?;
        let snap = self.catalog.snapshot();
        CloudDiscoveryService::new(&snap)
            .discover_preview(
                adapter.as_ref(),
                discovery_req,
                existing_doc,
                document_id,
                cancel,
            )
            .await
    }

    /// Lists allowlisted workspace IaC files safely (`WL-5` / 5C).
    pub fn list_workspace_iac_files(&self) -> Result<Vec<WorkspaceIacFileEntry>, ApplicationError> {
        self.workspace_iac
            .list_iac_files(MAX_IAC_LIST_FILES, MAX_IAC_DIR_DEPTH)
            .map_err(ApplicationError::Port)
    }

    /// Compares diagram vs a workspace-relative IaC file and records an approval-gated drift proposal.
    pub fn compare_drift_from_workspace_path(
        &self,
        req: &DriftComparePathRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        self.runtime_runs
            .compare_drift_from_workspace_path(self.workspace_iac.as_ref(), req)
    }

    /// Applies an approved `drift_sync_proposal` (`iac_to_diagram` or `diagram_to_iac`).
    pub fn apply_drift_sync(
        &self,
        req: &DriftSyncApplyRequest,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        self.runtime_runs
            .apply_drift_sync(self.workspace_iac.as_ref(), req)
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

//! Read-only / stateless compute service facade shared across all CLI runtime modes.
//!
//! Deliberately exposes ZERO persistence writes, workspace FS writes, keyring writes,
//! catalog sync writes, or write-lease acquisition.
//! Intentionally free of `p2a_infrastructure` imports (`Gate 2`).

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_ai::AiProgressSink;
use p2a_application::{
    AiProposalPreview, AppServices, ApplicationError, ArchitectureReviewBundle,
    AskArchitectureRequest, AskArchitectureResponse, CatalogSummaryInfo, CostDeltaReport,
    DiscoveryPreview, DistillSpecRequest, DistillSpecResponse, DocumentExportRequest,
    DocumentExportResult, DrawioImportOptions, ExportArchitectureRequest, ExportArchitectureResult,
    FindingAutoFixPreview, GenerateTopologyRequest, GovernanceFailOn, GovernanceReportService,
    HclValidationReport, IacImportPreview, IacTargetFormat, ImportArchitectureResult,
    LiveGovernanceReviewBundle, LoopbackRuntimeDescriptor, McpPolicyRequest,
    MultipageBundleRequest, OnlinePricingOutcome, PatchTopologyRequest, PolicyWaiver,
    PreparedMultipageBundle, PricingEstimateOptions, RenderArchitectureRequest,
    RenderArchitectureResult, ReviewDocumentRequest, SandboxHclValidationResult,
    SourceComparisonBundle, SourceOfTruthPolicy, StickyPolicySnapshot, TerraformBundle,
    ToolCatalogView, ValidatorOptions, WorkspacePolicySpec,
};
use p2a_ports::cloud::AvailableAwsProfiles;
use p2a_ports::{
    AiDeltaSink, AiProviderPort, CancellationCheck, CloudDiscoveryTargetRequest, DiscoveryRequest,
    IacCliValidatorPort, LiveGovernanceScanRequest,
};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::{ArchitectureDocument, ValidationReport};

use crate::commands::CliFailure;
use crate::composition_ws_access::OwnedCliReadServices;
use crate::composition_ws_fs::validate_workspace_relative_str;

/// Read-only / stateless compute service facade shared across all CLI runtime modes.
///
/// Deliberately exposes ZERO persistence writes, workspace FS writes, keyring writes,
/// catalog sync writes, or write-lease acquisition.
#[derive(Clone, Copy)]
pub struct CliReadServices<'a>(&'a Arc<AppServices>);

impl<'a> CliReadServices<'a> {
    pub(crate) fn new(services: &'a Arc<AppServices>) -> Self {
        Self(services)
    }

    pub fn to_owned_reader(self) -> OwnedCliReadServices {
        OwnedCliReadServices::new(Arc::clone(self.0))
    }

    pub(crate) fn read_workspace_rel_bounded(
        &self,
        rel_path: &str,
        max_bytes: usize,
        label: &str,
    ) -> Result<Option<String>, CliFailure> {
        let _ = validate_workspace_relative_str(rel_path, label)?;
        self.0
            .workspace_policy()
            .read_optional_workspace_rel_file(rel_path, max_bytes)
            .map_err(|err| CliFailure::from_application_error(&err))
    }

    pub fn catalog_summary(&self) -> CatalogSummaryInfo {
        self.0.document_queries().catalog_summary()
    }

    pub fn catalog_asset_mode_str(&self) -> String {
        self.0.document_queries().catalog_summary().asset_mode
    }

    pub fn search_catalog(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry> {
        self.0.document_queries().search_catalog(query, limit)
    }

    pub fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        strict_aws: bool,
        include_best_practices: bool,
    ) -> ValidationReport {
        let mut req = RenderArchitectureRequest::default();
        req.validator_options.strict_aws = strict_aws;
        req.validator_options.include_best_practices = include_best_practices;
        self.0
            .document_queries()
            .validate_document(doc, req.validator_options)
    }

    pub fn governance_reports(&self) -> GovernanceReportService {
        self.0.governance_drift().reports()
    }

    pub fn parse_waivers_str(&self, raw: &str) -> Result<Vec<PolicyWaiver>, ApplicationError> {
        p2a_application::parse_trusted_waivers_str(raw)
    }

    pub fn evaluate_governance_fail_on(
        &self,
        cli_explicit: Option<GovernanceFailOn>,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<GovernanceFailOn, ApplicationError> {
        self.0
            .workspace_policy()
            .evaluate_governance_fail_on(cli_explicit, policy)
    }

    pub fn refresh_sticky_policy(
        &self,
        request: &McpPolicyRequest,
        catalog: Option<&ToolCatalogView>,
        previous: Option<&StickyPolicySnapshot>,
    ) -> Result<StickyPolicySnapshot, ApplicationError> {
        self.0
            .workspace_policy()
            .refresh_sticky_policy(request, catalog, previous)
    }

    pub fn bundle_fails_threshold(
        &self,
        bundle: &ArchitectureReviewBundle,
        threshold: GovernanceFailOn,
    ) -> bool {
        self.0
            .workspace_policy()
            .policy_service()
            .bundle_fails_threshold(bundle, threshold)
    }

    pub fn review_document_with_budget_policy(
        &self,
        req: ReviewDocumentRequest<'_>,
    ) -> Result<ArchitectureReviewBundle, ApplicationError> {
        self.0
            .governance_drift()
            .review_document_with_budget_policy(req)
    }

    pub async fn review_document_with_live_governance(
        &self,
        req: ReviewDocumentRequest<'_>,
        live_request: LiveGovernanceScanRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<LiveGovernanceReviewBundle, ApplicationError> {
        self.0
            .governance_drift()
            .review_document_with_live_governance(req, live_request, cancel)
            .await
    }

    pub fn preview_finding_autofix_with_live_catalog(
        &self,
        doc: &ArchitectureDocument,
        finding_id: &str,
        policy_monthly_budget_usd: Option<f64>,
        request_monthly_budget_usd: Option<f64>,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<FindingAutoFixPreview, ApplicationError> {
        self.0
            .governance_drift()
            .preview_finding_autofix_with_live_catalog(
                doc,
                finding_id,
                policy_monthly_budget_usd,
                request_monthly_budget_usd,
                now_epoch_secs,
                cancel,
            )
    }

    pub fn generate_iac_bundle(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        format: IacTargetFormat,
        validator_options: ValidatorOptions,
    ) -> Result<TerraformBundle, ApplicationError> {
        self.0
            .governance_drift()
            .generate_iac_bundle(doc, page_id, format, validator_options)
    }

    pub fn validate_hcl_offline(&self, files: &BTreeMap<String, String>) -> HclValidationReport {
        self.0.governance_drift().validate_hcl_offline(files)
    }

    pub fn validate_hcl_with_sandbox_with_plugin_dir(
        &self,
        files: &BTreeMap<String, String>,
        plugin_dir: Option<&str>,
        cli_override: Option<&dyn IacCliValidatorPort>,
        cancel: &dyn CancellationCheck,
    ) -> Result<SandboxHclValidationResult, ApplicationError> {
        self.0
            .governance_drift()
            .validate_hcl_with_sandbox_with_plugin_dir(files, plugin_dir, cli_override, cancel)
    }

    pub fn import_iac_preview(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
    ) -> Result<IacImportPreview, ApplicationError> {
        self.0
            .governance_drift()
            .import_iac_preview(source_kind, source_id, content)
    }

    pub fn compare_diagram_against_iac(
        &self,
        doc: &ArchitectureDocument,
        source_kind: &str,
        source_id: &str,
        content: &str,
        policy: SourceOfTruthPolicy,
        base_revision: &str,
    ) -> Result<SourceComparisonBundle, ApplicationError> {
        self.0.governance_drift().compare_diagram_against_iac(
            doc,
            source_kind,
            source_id,
            content,
            policy,
            base_revision,
        )
    }

    pub fn prepare_multipage_bundle(
        &self,
        doc: &ArchitectureDocument,
        req: &MultipageBundleRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PreparedMultipageBundle, ApplicationError> {
        self.0
            .render_export()
            .prepare_multipage_bundle(doc, req, cancel)
    }

    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.0
            .render_export()
            .render_architecture(doc, request, cancel)
    }

    pub fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        self.0
            .render_export()
            .export_architecture(doc, request, cancel)
    }

    pub fn export_architecture_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        explicit_scale: Option<f32>,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        self.0
            .render_export()
            .export_architecture_with_scale(doc, request, explicit_scale, cancel)
    }

    pub fn export_document_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        self.0
            .render_export()
            .export_document_with_scale(doc, request, scale, cancel)
    }

    pub fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        strict_aws: bool,
        include_best_practices: bool,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let mut req = RenderArchitectureRequest::default();
        req.validator_options.strict_aws = strict_aws;
        req.validator_options.include_best_practices = include_best_practices;
        self.0
            .render_export()
            .import_drawio_preview(bytes, options, req.validator_options)
    }

    pub fn compute_pricing_delta_with_options(
        &self,
        before_doc: &ArchitectureDocument,
        proposed_doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<CostDeltaReport, ApplicationError> {
        self.0
            .cloud_pricing()
            .compute_pricing_delta_with_options(before_doc, proposed_doc, options)
    }

    pub fn has_cloud_pricing(&self) -> bool {
        self.0.cloud_pricing().has_cloud_pricing()
    }

    pub async fn estimate_online_cost_with_profile(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
        profile: Option<&str>,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        self.0
            .cloud_pricing()
            .estimate_online_cost_with_profile(doc, options, profile.map(str::to_string), cancel)
            .await
    }

    pub async fn sync_official_bulk_pricing(
        &self,
        request: p2a_ports::BulkPricingSyncRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<p2a_ports::BulkPricingSyncResult, ApplicationError> {
        self.0
            .cloud_pricing()
            .sync_official_bulk_pricing(request, cancel)
            .await
    }

    pub fn list_aws_profiles(&self) -> AvailableAwsProfiles {
        self.0.cloud_pricing().list_aws_profiles()
    }

    pub fn validate_loopback_http_endpoint(&self, raw: &str) -> Result<String, ApplicationError> {
        self.0.cloud_pricing().validate_loopback_http_endpoint(raw)
    }

    pub async fn discover_cloud_preview(
        &self,
        target_req: &CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        existing_doc: Option<&ArchitectureDocument>,
        document_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        self.0
            .cloud_pricing()
            .discover_cloud_preview(target_req, discovery_req, existing_doc, document_id, cancel)
            .await
    }

    pub async fn generate_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        self.0
            .ai_architect()
            .generate_topology_with_progress(provider, req, cancel, progress)
            .await
    }

    pub async fn patch_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        self.0
            .ai_architect()
            .patch_topology_with_progress(provider, base_doc, req, cancel, progress)
            .await
    }

    pub async fn distill_spec_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &DistillSpecRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<DistillSpecResponse, ApplicationError> {
        self.0
            .ai_architect()
            .distill_spec_with_progress(provider, req, cancel, progress)
            .await
    }

    pub async fn ask_architecture_question_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &AskArchitectureRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
        delta_sink: Option<Arc<dyn AiDeltaSink>>,
    ) -> Result<AskArchitectureResponse, ApplicationError> {
        self.0
            .ai_architect()
            .ask_architecture_question_with_progress(
                provider, base_doc, req, cancel, progress, delta_sink,
            )
            .await
    }

    pub fn load_workspace_policy(
        &self,
        catalog: Option<&p2a_application::ToolCatalogView>,
    ) -> Result<Option<WorkspacePolicySpec>, ApplicationError> {
        self.0.workspace_policy().load_workspace_policy(catalog)
    }

    pub fn read_verified_runtime_descriptor(
        &self,
    ) -> Result<Option<LoopbackRuntimeDescriptor>, ApplicationError> {
        self.0
            .proposal_workflow()
            .handoff()
            .read_verified_descriptor()
    }
}

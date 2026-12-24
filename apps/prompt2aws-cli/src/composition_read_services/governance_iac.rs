//! Governance, review, waiver, drift, IaC, and specification methods for [`super::CliReadServices`].

use std::collections::BTreeMap;

use p2a_application::{
    ApplicationError, ArchitectureReviewBundle, FindingAutoFixPreview, GenerateSpecRequest,
    GeneratedArchitectureSpec, GovernanceFailOn, GovernanceReportService, HclValidationReport,
    IacImportPreview, IacTargetFormat, LiveGovernanceReviewBundle, McpPolicyRequest,
    PatchTopologyRequest, PolicyWaiver, ReviewDocumentRequest, SandboxHclValidationResult,
    SourceComparisonBundle, SourceOfTruthPolicy, StickyPolicySnapshot, TerraformBundle,
    ToolCatalogView, ValidatorOptions, WorkspacePolicySpec,
};
use p2a_ports::{
    AiProviderPort, CancellationCheck, IacCliValidatorPort, LiveGovernanceScanRequest,
};
use p2a_schema::ArchitectureDocument;

use super::CliReadServices;

impl CliReadServices<'_> {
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
            .review_fails_threshold(&bundle.review, threshold)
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

    pub fn generate_architecture_spec(
        &self,
        doc: &ArchitectureDocument,
        req: &GenerateSpecRequest,
    ) -> Result<GeneratedArchitectureSpec, ApplicationError> {
        self.0
            .governance_drift()
            .generate_architecture_spec(doc, req)
    }

    pub async fn enhance_architecture_spec_with_ai(
        &self,
        provider: &dyn AiProviderPort,
        baseline: &GeneratedArchitectureSpec,
        request_id: &str,
        model_override: Option<String>,
        cancel: &dyn CancellationCheck,
    ) -> Result<GeneratedArchitectureSpec, ApplicationError> {
        self.0
            .ai_architect()
            .enhance_architecture_spec_with_ai(
                provider,
                baseline,
                request_id,
                model_override,
                cancel,
            )
            .await
    }

    pub async fn patch_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn p2a_ai::AiProgressSink,
    ) -> Result<p2a_application::AiProposalPreview, ApplicationError> {
        self.0
            .ai_architect()
            .patch_topology_with_progress(provider, base_doc, req, cancel, progress)
            .await
    }

    pub fn load_workspace_policy(
        &self,
        catalog: Option<&ToolCatalogView>,
    ) -> Result<Option<WorkspacePolicySpec>, ApplicationError> {
        self.0.workspace_policy().load_workspace_policy(catalog)
    }
}

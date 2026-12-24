//! Application orchestration for Executable Cloud Architecture (§2.2):
//! - `ReviewArchitecture` + `EvaluateGuardrails` (with offline pricing + Cost Delta)
//! - `ValidateIaC` (offline static + optional sandboxed CLI port)
//! - `ImportIaCPreview` (Terraform HCL, Terraform JSON state/plan, CloudFormation/CDK)
//! - `CompareArchitectureSources` + bidirectional sync proposals

mod discovered_compare;
pub(crate) mod governance_report;
mod live_reconcile;
mod preview;
pub(crate) mod waivers;

pub use discovered_compare::CompareDiagramDiscoveredRequest;
pub use live_reconcile::{
    reconcile_review, LiveGovernanceMatchConfidence, LiveGovernanceNodeMatch,
    LiveGovernanceReviewBundle,
};

use p2a_catalog::CatalogRegistry;
use p2a_drift::{
    compare_diagram_with_source, normalize_document_to_source_graph, propose_diagram_to_iac_patch,
    propose_source_to_diagram_patch, ArchitectureSourceKind, DiagramToIacProposal, DriftReport,
    SourceOfTruthPolicy, SourceToDiagramProposal,
};
use p2a_iac::IacImportPreview;
use p2a_ports::{BulkPricingSnapshotData, CancellationCheck};
use p2a_schema::patch::{PatchActor, TopologyPatch};
use p2a_schema::ArchitectureDocument;
use p2a_well_architected::{
    evaluate_guardrails, evaluate_guardrails_with_catalog, render_review_markdown,
    review_architecture, review_architecture_with_catalog, ArchitectureReviewReport, AutoFixPlan,
    PolicyWaiver,
};
use serde::{Deserialize, Serialize};

use self::preview::{
    preview_finding_autofix_impl, preview_patch_guardrails_impl, review_opts_from_eval,
};
use crate::pricing_service::{
    estimate_architecture_cost_offline, evaluate_budget_against_pricing, BudgetEstimateEvaluation,
    CostDeltaReport, PricingReport,
};
use crate::render_export::iac_service::parse_iac_preview;
pub use crate::render_export::iac_service::{IacImportPreviewBundle, MAX_IAC_PREVIEW_BYTES};
use crate::render_export::RenderArchitectureResult;
use crate::workspace_policy::resolve_effective_monthly_budget_usd;
use crate::ApplicationError;

/// Parses a user-supplied drift/guardrail conflict policy string into a canonical
/// [`SourceOfTruthPolicy`] (defaults to [`SourceOfTruthPolicy::ManualApprovalMerge`]).
pub fn parse_guardrail_policy(raw: Option<&str>) -> SourceOfTruthPolicy {
    match raw
        .unwrap_or("manual_approval_merge")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "diagram_first" | "diagram_primary" | "diagram" => SourceOfTruthPolicy::DiagramFirst,
        "terraform_first" | "iac_primary" | "iac" => SourceOfTruthPolicy::TerraformFirst,
        "cloud_account_first" | "live_readonly_audit" | "audit" => {
            SourceOfTruthPolicy::CloudAccountFirst
        }
        _ => SourceOfTruthPolicy::ManualApprovalMerge,
    }
}

/// Combined review result pairing offline pricing with Well-Architected & Guardrails findings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchitectureReviewBundle {
    pub review: ArchitectureReviewReport,
    pub pricing: PricingReport,
    pub budget_evaluation: BudgetEstimateEvaluation,
    pub markdown_report: String,
}

/// Preview-only evaluation of a `TopologyPatch` BEFORE user approval (§4 A2 & §5 B1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchGuardrailPreview {
    pub committed: bool,
    pub proposed_review: ArchitectureReviewReport,
    pub cost_delta: CostDeltaReport,
    pub budget_evaluation: BudgetEstimateEvaluation,
    pub iac_proposal: DiagramToIacProposal,
}

/// Preview-only evaluation of a 1-click Well-Architected Auto-Fix (never mutates `doc`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindingAutoFixPreview {
    pub auto_fix: AutoFixPlan,
    pub proposed_document: ArchitectureDocument,
    pub guardrail_preview: PatchGuardrailPreview,
    pub after_layout: RenderArchitectureResult,
    pub edit_gate_fingerprint: String,
    pub committed: bool,
}

/// Result of comparing a diagram against an external IaC source (preview + directional proposals).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceComparisonBundle {
    pub import_preview: IacImportPreview,
    pub drift: DriftReport,
    pub source_to_diagram_proposal: SourceToDiagramProposal,
    pub diagram_to_iac_proposal: DiagramToIacProposal,
}

/// Request bundle for [`ArchitectureGovernanceService::review_document_with_budget_policy`].
#[derive(Debug, Clone)]
pub struct ReviewDocumentRequest<'a> {
    pub doc: &'a ArchitectureDocument,
    pub policy_budget_usd: Option<f64>,
    pub request_budget_usd: Option<f64>,
    pub waivers: Vec<PolicyWaiver>,
    pub now_epoch_secs: u64,
    pub strict_guardrails: bool,
    pub include_not_applicable: bool,
}

/// Request bundle for [`ArchitectureGovernanceService::preview_patch_guardrails_with_catalog`].
#[derive(Debug, Clone)]
pub struct PreviewPatchGuardrailsRequest<'a> {
    pub current_doc: &'a ArchitectureDocument,
    pub patch: &'a TopologyPatch,
    pub policy_budget_usd: Option<f64>,
    pub request_budget_usd: Option<f64>,
    pub waivers: Vec<PolicyWaiver>,
    pub now_epoch_secs: u64,
}

/// Request bundle for [`ArchitectureGovernanceService::preview_finding_autofix_with_budget_policy`].
pub struct FindingAutoFixRequest<'a> {
    pub doc: &'a ArchitectureDocument,
    pub registry: &'a CatalogRegistry,
    pub finding_id: &'a str,
    pub policy_budget_usd: Option<f64>,
    pub request_budget_usd: Option<f64>,
    pub now_epoch_secs: u64,
    pub cancel: &'a dyn CancellationCheck,
}

impl std::fmt::Debug for FindingAutoFixRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FindingAutoFixRequest")
            .field("finding_id", &self.finding_id)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`ArchitectureGovernanceService::compare_diagram_against_iac_with_actor`].
#[derive(Debug, Clone)]
pub struct CompareDiagramIacRequest<'a> {
    pub diagram_doc: &'a ArchitectureDocument,
    pub source_kind: &'a str,
    pub source_id: &'a str,
    pub content: &'a str,
    pub policy: SourceOfTruthPolicy,
    pub observed_at: &'a str,
    pub actor: PatchActor,
}

/// Stateless pure-core application service orchestrating Well-Architected, IaC, and Drift use cases.
#[derive(Debug, Default, Clone, Copy)]
pub struct ArchitectureGovernanceService;

impl ArchitectureGovernanceService {
    pub fn new() -> Self {
        Self
    }

    /// Runs offline pricing + 6-pillar Well-Architected & Guardrails review on `doc` (pure, zero mutation).
    pub fn review_document(
        &self,
        doc: &ArchitectureDocument,
        monthly_budget_usd: Option<f64>,
        waivers: Vec<PolicyWaiver>,
        now_epoch_secs: u64,
        strict_guardrails: bool,
        include_not_applicable: bool,
    ) -> Result<ArchitectureReviewBundle, ApplicationError> {
        self.review_document_with_budget_policy(ReviewDocumentRequest {
            doc,
            policy_budget_usd: None,
            request_budget_usd: monthly_budget_usd,
            waivers,
            now_epoch_secs,
            strict_guardrails,
            include_not_applicable,
        })
    }

    /// Runs offline pricing + 6-pillar Well-Architected & Guardrails review tightening `request_budget_usd`
    /// against `policy_budget_usd` via the shared `CORE-P1-5` monthly estimate ceiling contract.
    pub fn review_document_with_budget_policy(
        &self,
        req: ReviewDocumentRequest<'_>,
    ) -> Result<ArchitectureReviewBundle, ApplicationError> {
        self.review_document_inner(None, req, None)
    }

    /// Runs offline pricing + 6-pillar review using an injected [`CatalogRegistry`] snapshot (`S3-1`).
    pub fn review_document_with_catalog(
        &self,
        registry: &CatalogRegistry,
        req: ReviewDocumentRequest<'_>,
    ) -> Result<ArchitectureReviewBundle, ApplicationError> {
        self.review_document_inner(Some(registry), req, None)
    }

    /// Runs review using verified cached bulk pricing when available.
    pub fn review_document_with_catalog_and_pricing_snapshot(
        &self,
        registry: &CatalogRegistry,
        req: ReviewDocumentRequest<'_>,
        snapshot: Option<&BulkPricingSnapshotData>,
    ) -> Result<ArchitectureReviewBundle, ApplicationError> {
        self.review_document_inner(Some(registry), req, snapshot)
    }

    fn review_document_inner(
        &self,
        registry: Option<&CatalogRegistry>,
        req: ReviewDocumentRequest<'_>,
        pricing_snapshot: Option<&BulkPricingSnapshotData>,
    ) -> Result<ArchitectureReviewBundle, ApplicationError> {
        let eff_budget =
            resolve_effective_monthly_budget_usd(req.policy_budget_usd, req.request_budget_usd)?;
        let pricing = match pricing_snapshot {
            Some(snapshot) => crate::pricing_service::estimate_offline_for_page_with_snapshot(
                req.doc,
                &crate::pricing_service::PricingEstimateOptions::default(),
                Some(snapshot),
            )?,
            None => estimate_architecture_cost_offline(req.doc, None)?,
        };
        let budget_evaluation = evaluate_budget_against_pricing(&pricing, eff_budget);
        let opts = review_opts_from_eval(
            req.now_epoch_secs,
            eff_budget,
            &pricing,
            &budget_evaluation,
            req.waivers,
            req.include_not_applicable,
            req.strict_guardrails,
        );
        let review = match (req.strict_guardrails, registry) {
            (true, Some(reg)) => evaluate_guardrails_with_catalog(req.doc, opts, reg)?,
            (true, None) => evaluate_guardrails(req.doc, opts)?,
            (false, Some(reg)) => review_architecture_with_catalog(req.doc, &opts, reg)?,
            (false, None) => review_architecture(req.doc, &opts)?,
        };
        let markdown_report = render_review_markdown(&review);
        Ok(ArchitectureReviewBundle {
            review,
            pricing,
            budget_evaluation,
            markdown_report,
        })
    }

    /// Evaluates a candidate `TopologyPatch` in pure preview mode (never mutates stored state).
    pub fn preview_patch_guardrails(
        &self,
        current_doc: &ArchitectureDocument,
        patch: &TopologyPatch,
        monthly_budget_usd: Option<f64>,
        waivers: Vec<PolicyWaiver>,
        now_epoch_secs: u64,
    ) -> Result<PatchGuardrailPreview, ApplicationError> {
        self.preview_patch_guardrails_with_budget_policy(
            current_doc,
            patch,
            None,
            monthly_budget_usd,
            waivers,
            now_epoch_secs,
        )
    }

    /// Patch guardrail preview tightening `request_budget_usd` against `policy_budget_usd` (`CORE-P1-5`).
    pub fn preview_patch_guardrails_with_budget_policy(
        &self,
        current_doc: &ArchitectureDocument,
        patch: &TopologyPatch,
        policy_budget_usd: Option<f64>,
        request_budget_usd: Option<f64>,
        waivers: Vec<PolicyWaiver>,
        now_epoch_secs: u64,
    ) -> Result<PatchGuardrailPreview, ApplicationError> {
        preview_patch_guardrails_impl(
            current_doc,
            patch,
            policy_budget_usd,
            request_budget_usd,
            waivers,
            now_epoch_secs,
            None,
        )
    }

    /// Patch guardrail preview using an injected [`CatalogRegistry`] snapshot (`S3-1`).
    pub fn preview_patch_guardrails_with_catalog(
        &self,
        registry: &CatalogRegistry,
        req: PreviewPatchGuardrailsRequest<'_>,
    ) -> Result<PatchGuardrailPreview, ApplicationError> {
        preview_patch_guardrails_impl(
            req.current_doc,
            req.patch,
            req.policy_budget_usd,
            req.request_budget_usd,
            req.waivers,
            req.now_epoch_secs,
            Some(registry),
        )
    }

    /// Generates a deterministic 1-click Auto-Fix preview for `finding_id` without mutating `doc`.
    pub fn preview_finding_autofix(
        &self,
        doc: &ArchitectureDocument,
        registry: &CatalogRegistry,
        finding_id: &str,
        monthly_budget_usd: Option<f64>,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<FindingAutoFixPreview, ApplicationError> {
        self.preview_finding_autofix_with_budget_policy(FindingAutoFixRequest {
            doc,
            registry,
            finding_id,
            policy_budget_usd: None,
            request_budget_usd: monthly_budget_usd,
            now_epoch_secs,
            cancel,
        })
    }

    /// 1-click Auto-Fix preview tightening `request_budget_usd` against `policy_budget_usd` (`CORE-P1-5`).
    pub fn preview_finding_autofix_with_budget_policy(
        &self,
        req: FindingAutoFixRequest<'_>,
    ) -> Result<FindingAutoFixPreview, ApplicationError> {
        preview_finding_autofix_impl(
            req.doc,
            req.registry,
            req.finding_id,
            req.policy_budget_usd,
            req.request_budget_usd,
            req.now_epoch_secs,
            req.cancel,
        )
    }

    /// Compares a canonical diagram against an external IaC source and returns DriftReport + bidirectional sync proposals.
    pub fn compare_diagram_against_iac(
        &self,
        diagram_doc: &ArchitectureDocument,
        source_kind: &str,
        source_id: &str,
        content: &str,
        policy: SourceOfTruthPolicy,
        observed_at: &str,
    ) -> Result<SourceComparisonBundle, ApplicationError> {
        self.compare_diagram_against_iac_with_actor(CompareDiagramIacRequest {
            diagram_doc,
            source_kind,
            source_id,
            content,
            policy,
            observed_at,
            actor: PatchActor::Cli,
        })
    }

    /// Compares a canonical diagram against an external IaC source using explicit `PatchActor` provenance.
    pub fn compare_diagram_against_iac_with_actor(
        &self,
        req: CompareDiagramIacRequest<'_>,
    ) -> Result<SourceComparisonBundle, ApplicationError> {
        let import_preview = parse_iac_preview(req.source_kind, req.source_id, req.content)?;
        let kind_enum = match import_preview.source_kind.as_str() {
            "terraform_state_plan_json" => ArchitectureSourceKind::TerraformState,
            "cdk_cloudformation" => ArchitectureSourceKind::CdkCloudFormation,
            "cloudformation_template" => ArchitectureSourceKind::CloudFormationTemplate,
            _ => ArchitectureSourceKind::TerraformSource,
        };
        let src_graph = normalize_document_to_source_graph(
            &import_preview.document,
            kind_enum,
            req.source_id,
            req.observed_at,
        )?;
        let drift = compare_diagram_with_source(req.diagram_doc, &src_graph, req.policy)?;
        let source_to_diagram_proposal = propose_source_to_diagram_patch(
            req.diagram_doc,
            &import_preview.document,
            &drift,
            req.actor,
        )?;
        let diagram_to_iac_proposal =
            propose_diagram_to_iac_patch(&import_preview.document, req.diagram_doc)?;
        Ok(SourceComparisonBundle {
            import_preview,
            drift,
            source_to_diagram_proposal,
            diagram_to_iac_proposal,
        })
    }

    /// Compares a canonical diagram against a read-only discovered AWS/MiniStack document.
    ///
    /// Read-only invariant: `diagram_to_iac_proposal` is stubbed out (`requires_approval = false`,
    /// zero operations) so live cloud discovery NEVER enables cloud writeback.
    pub fn compare_diagram_against_discovered_doc(
        &self,
        req: CompareDiagramDiscoveredRequest<'_>,
    ) -> Result<SourceComparisonBundle, ApplicationError> {
        discovered_compare::compare_diagram_against_discovered_doc_impl(req)
    }
}

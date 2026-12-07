//! Application orchestration for Executable Cloud Architecture (§2.2):
//! - `ReviewArchitecture` + `EvaluateGuardrails` (with offline pricing + Cost Delta)
//! - `ValidateIaC` (offline static + optional sandboxed CLI port)
//! - `ImportIaCPreview` (Terraform HCL, Terraform JSON state/plan, CloudFormation/CDK)
//! - `CompareArchitectureSources` + `ProposeDiagramToIaCPatch` + `ProposeIaCToDiagramPatch`

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_drift::{
    compare_diagram_with_source, normalize_document_to_source_graph, propose_diagram_to_iac_patch,
    propose_source_to_diagram_patch, ArchitectureSourceKind, DiagramToIacProposal, DriftReport,
    SourceOfTruthPolicy, SourceToDiagramProposal,
};
use p2a_iac::{
    import_cloudformation_template, import_terraform_hcl, import_terraform_json,
    validate_hcl_files, HclValidationReport, IacImportPreview,
};
use p2a_layout::LayoutResult;
use p2a_ports::{
    CancellationCheck, IacCliValidationOutcome, IacCliValidationRequest, IacCliValidatorPort,
    NeverCancelled, PortError,
};
use p2a_schema::patch::{apply_topology_patch, TopologyPatch};
use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use p2a_well_architected::{
    evaluate_guardrails, propose_finding_autofix, render_review_markdown, review_architecture,
    ArchitectureReviewReport, AutoFixPlan, PolicyWaiver, ReviewOptions,
};
use serde::{Deserialize, Serialize};

use crate::pricing_service::{
    compute_cost_delta, estimate_architecture_cost_offline, CostDeltaReport, PricingReport,
};
use crate::render_export_service::{
    LayoutService, RenderArchitectureRequest, RenderArchitectureResult,
};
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
    pub markdown_report: String,
}

/// Preview-only evaluation of a `TopologyPatch` BEFORE user approval (§4 A2 & §5 B1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchGuardrailPreview {
    pub committed: bool,
    pub proposed_review: ArchitectureReviewReport,
    pub cost_delta: CostDeltaReport,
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

/// Maximum IaC preview input or serialized preview payload size (2 MiB, `WLP-4`).
pub const MAX_IAC_PREVIEW_BYTES: usize = 2 * 1024 * 1024;

/// Best-effort IaC import preview bundled with validation and optional page layouts (`WLP-4`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IacImportPreviewBundle {
    pub preview: IacImportPreview,
    pub validation: ValidationReport,
    pub page_layouts: Vec<LayoutResult>,
    pub layout_unavailable_reason: Option<String>,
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
        let pricing = estimate_architecture_cost_offline(doc, None)?;
        let opts = ReviewOptions {
            now_epoch_secs,
            monthly_budget_usd,
            estimated_monthly_usd: Some(pricing.total_monthly_usd_est),
            unpriced_node_ids: pricing.unpriced_node_ids.clone(),
            waivers,
            include_not_applicable,
            strict_guardrails,
        };
        let review = if strict_guardrails {
            evaluate_guardrails(doc, opts)?
        } else {
            review_architecture(doc, &opts)?
        };
        let markdown_report = render_review_markdown(&review);
        Ok(ArchitectureReviewBundle {
            review,
            pricing,
            markdown_report,
        })
    }

    /// Evaluates a candidate `TopologyPatch` in pure preview mode (never mutates stored state),
    /// returning proposed guardrails, Cost Delta (before vs after), and Diagram->IaC patch proposal.
    pub fn preview_patch_guardrails(
        &self,
        current_doc: &ArchitectureDocument,
        patch: &TopologyPatch,
        monthly_budget_usd: Option<f64>,
        waivers: Vec<PolicyWaiver>,
        now_epoch_secs: u64,
    ) -> Result<PatchGuardrailPreview, ApplicationError> {
        let proposed_doc = match apply_topology_patch(current_doc, patch)? {
            p2a_schema::patch::PatchApplyOutcome::Applied { document, .. } => *document,
            p2a_schema::patch::PatchApplyOutcome::Conflict { conflict } => {
                return Err(ApplicationError::Conflict {
                    code: "PATCH_CONFLICT",
                    message: format!("[{}] {}", conflict.code, conflict.message),
                });
            }
        };
        let cost_delta = compute_cost_delta(current_doc, &proposed_doc, None)?;
        let review_opts = ReviewOptions {
            now_epoch_secs,
            monthly_budget_usd,
            estimated_monthly_usd: Some(cost_delta.proposed_estimate.total_monthly_usd_est),
            unpriced_node_ids: cost_delta.proposed_estimate.unpriced_node_ids.clone(),
            waivers,
            include_not_applicable: false,
            strict_guardrails: true,
        };
        let proposed_review = evaluate_guardrails(&proposed_doc, review_opts)?;
        let iac_proposal = propose_diagram_to_iac_patch(current_doc, &proposed_doc)?;
        Ok(PatchGuardrailPreview {
            committed: false,
            proposed_review,
            cost_delta,
            iac_proposal,
        })
    }

    /// Generates a deterministic 1-click Auto-Fix preview for `finding_id` without mutating `doc`,
    /// returning the candidate `AutoFixPlan`, patched document, Cost Delta + Guardrails preview,
    /// deterministic Rust layout preview, and Edit Gate base topology fingerprint.
    pub fn preview_finding_autofix(
        &self,
        doc: &ArchitectureDocument,
        registry: &CatalogRegistry,
        finding_id: &str,
        monthly_budget_usd: Option<f64>,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<FindingAutoFixPreview, ApplicationError> {
        if cancel.is_cancelled() {
            return Err(ApplicationError::Port(PortError::cancelled()));
        }

        let edit_gate_fingerprint = fingerprint_topology(doc)?;
        let baseline_pricing = estimate_architecture_cost_offline(doc, None)?;
        let review_opts = ReviewOptions {
            now_epoch_secs,
            monthly_budget_usd,
            estimated_monthly_usd: Some(baseline_pricing.total_monthly_usd_est),
            unpriced_node_ids: baseline_pricing.unpriced_node_ids,
            waivers: Vec::new(),
            include_not_applicable: false,
            strict_guardrails: false,
        };
        let auto_fix = propose_finding_autofix(doc, finding_id, &review_opts)?;

        let proposed_document = match apply_topology_patch(doc, &auto_fix.patch)? {
            p2a_schema::patch::PatchApplyOutcome::Applied { document, .. } => {
                canonicalize_document(&document)
            }
            p2a_schema::patch::PatchApplyOutcome::Conflict { conflict } => {
                return Err(ApplicationError::Conflict {
                    code: "PATCH_CONFLICT",
                    message: format!("[{}] {}", conflict.code, conflict.message),
                });
            }
        };

        let guardrail_preview = self.preview_patch_guardrails(
            doc,
            &auto_fix.patch,
            monthly_budget_usd,
            Vec::new(),
            now_epoch_secs,
        )?;
        let after_layout = LayoutService::new(registry).render_architecture_cancellable(
            &proposed_document,
            &RenderArchitectureRequest {
                page_id: Some(auto_fix.patch.target_page_id.clone()),
                ..Default::default()
            },
            cancel,
        )?;

        Ok(FindingAutoFixPreview {
            auto_fix,
            proposed_document,
            guardrail_preview,
            after_layout,
            edit_gate_fingerprint,
            committed: false,
        })
    }

    /// Validates Terraform `.tf` files offline using pure HCL parser & static security checks.
    pub fn validate_iac_offline(&self, files: &BTreeMap<String, String>) -> HclValidationReport {
        validate_hcl_files(files)
    }

    /// Runs offline validation followed by an optional sandboxed external CLI validator port.
    pub fn validate_iac_with_cli(
        &self,
        files: &BTreeMap<String, String>,
        cli_validator: &dyn IacCliValidatorPort,
    ) -> Result<(HclValidationReport, IacCliValidationOutcome), ApplicationError> {
        self.validate_iac_with_cli_cancellable(files, cli_validator, &NeverCancelled)
    }

    /// Cancellable variant running mandatory offline static HCL security validation BEFORE
    /// invoking the sandboxed external CLI validator port (`P1-2`).
    pub fn validate_iac_with_cli_cancellable(
        &self,
        files: &BTreeMap<String, String>,
        cli_validator: &dyn IacCliValidatorPort,
        cancel: &dyn CancellationCheck,
    ) -> Result<(HclValidationReport, IacCliValidationOutcome), ApplicationError> {
        let offline = validate_hcl_files(files);
        if !offline.valid {
            return Err(ApplicationError::InvalidInput {
                code: "IAC_OFFLINE_VALIDATION_FAILED",
                message: format!(
                    "offline HCL validation failed with {} error(s); CLI skipped",
                    offline.error_count()
                ),
            });
        }
        let outcome = cli_validator.validate_hcl(
            &IacCliValidationRequest {
                files: files.clone(),
                ..Default::default()
            },
            cancel,
        )?;
        Ok((offline, outcome))
    }

    /// Imports Terraform HCL, Terraform JSON (`show -json`), or CloudFormation/CDK template as preview.
    pub fn import_iac_preview(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
    ) -> Result<IacImportPreview, ApplicationError> {
        match source_kind.trim().to_ascii_lowercase().as_str() {
            "terraform" | "terraform_hcl" | "terraform_source" | "hcl" => {
                let mut files = BTreeMap::new();
                files.insert(format!("{source_id}.tf"), content.to_string());
                Ok(import_terraform_hcl(source_id, &files))
            }
            "terraform_json" | "tfjson" | "terraform_state" | "terraform_plan" => {
                Ok(import_terraform_json(source_id, content)?)
            }
            "cloudformation" | "cfn" | "cdk" | "cdk_cloudformation" => {
                Ok(import_cloudformation_template(source_id, content)?)
            }
            other => Err(ApplicationError::InvalidInput {
                code: "IAC_UNSUPPORTED_SOURCE_KIND",
                message: format!(
                    "unsupported IaC source kind '{other}' (expected terraform|tfjson|cloudformation)"
                ),
            }),
        }
    }

    /// Imports an IaC payload as a non-mutating preview and computes best-effort `page_layouts` (`WLP-4`).
    ///
    /// Never fails on layout/validation blocking errors: catches `ValidationBlocked` or layout errors
    /// and returns `page_layouts: []` with `layout_unavailable_reason = Some(...)`.
    pub fn import_iac_preview_with_layout(
        &self,
        catalog: &CatalogRegistry,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError> {
        if content.len() > MAX_IAC_PREVIEW_BYTES {
            return Err(ApplicationError::InvalidInput {
                code: "PREVIEW_SIZE_LIMIT_EXCEEDED",
                message: format!(
                    "IaC preview input exceeds {} byte limit",
                    MAX_IAC_PREVIEW_BYTES
                ),
            });
        }
        let preview = self.import_iac_preview(source_kind, source_id, content)?;
        let render = LayoutService::new(catalog).render_architecture_cancellable(
            &preview.document,
            &RenderArchitectureRequest::default(),
            cancel,
        );
        let (validation, page_layouts, layout_unavailable_reason) = match render {
            Ok(res) => (res.validation, res.layouts, None),
            Err(ApplicationError::ValidationBlocked { report }) => {
                let err_count = report.errors().count();
                (
                    report,
                    Vec::new(),
                    Some(format!(
                        "VALIDATION_BLOCKED: {err_count} blocking validation error(s)"
                    )),
                )
            }
            Err(err) => {
                let validation = ArchitectureValidator::new(catalog)
                    .validate(&preview.document, ValidatorOptions::default());
                (
                    validation,
                    Vec::new(),
                    Some(format!("{}: {err}", err.error_code())),
                )
            }
        };
        Ok(IacImportPreviewBundle {
            preview,
            validation,
            page_layouts,
            layout_unavailable_reason,
        })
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
        let import_preview = self.import_iac_preview(source_kind, source_id, content)?;
        let kind_enum = match import_preview.source_kind.as_str() {
            "terraform_state_plan_json" => ArchitectureSourceKind::TerraformState,
            "cdk_cloudformation" => ArchitectureSourceKind::CdkCloudFormation,
            "cloudformation_template" => ArchitectureSourceKind::CloudFormationTemplate,
            _ => ArchitectureSourceKind::TerraformSource,
        };
        let src_graph = normalize_document_to_source_graph(
            &import_preview.document,
            kind_enum,
            source_id,
            observed_at,
        )?;
        let drift = compare_diagram_with_source(diagram_doc, &src_graph, policy)?;
        let source_to_diagram_proposal =
            propose_source_to_diagram_patch(diagram_doc, &import_preview.document, &drift)?;
        let diagram_to_iac_proposal =
            propose_diagram_to_iac_patch(&import_preview.document, diagram_doc)?;
        Ok(SourceComparisonBundle {
            import_preview,
            drift,
            source_to_diagram_proposal,
            diagram_to_iac_proposal,
        })
    }
}

//! Patch and 1-click Auto-Fix guardrail preview helpers (`governance_service`).

use p2a_catalog::CatalogRegistry;
use p2a_drift::propose_diagram_to_iac_patch;
use p2a_ports::{CancellationCheck, PortError};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyPatch};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};
use p2a_well_architected::{
    evaluate_guardrails, evaluate_guardrails_with_catalog, propose_finding_autofix_with_catalog,
    PolicyWaiver, ReviewOptions,
};

use super::{FindingAutoFixPreview, PatchGuardrailPreview};
use crate::pricing_service::{
    compute_cost_delta, estimate_architecture_cost_offline, evaluate_budget_against_pricing,
    BudgetEstimateEvaluation, PricingReport,
};
use crate::render_export::{LayoutService, RenderArchitectureRequest};
use crate::workspace_policy::resolve_effective_monthly_budget_usd;
use crate::ApplicationError;

pub(super) fn preview_patch_guardrails_impl(
    current_doc: &ArchitectureDocument,
    patch: &TopologyPatch,
    policy_budget_usd: Option<f64>,
    request_budget_usd: Option<f64>,
    waivers: Vec<PolicyWaiver>,
    now_epoch_secs: u64,
    registry: Option<&CatalogRegistry>,
) -> Result<PatchGuardrailPreview, ApplicationError> {
    let eff_budget = resolve_effective_monthly_budget_usd(policy_budget_usd, request_budget_usd)?;
    let proposed_doc = apply_patch_preview_doc(current_doc, patch)?;
    let cost_delta = compute_cost_delta(current_doc, &proposed_doc, None)?;
    let budget_evaluation =
        evaluate_budget_against_pricing(&cost_delta.proposed_estimate, eff_budget);
    let review_opts = review_opts_from_eval(
        now_epoch_secs,
        eff_budget,
        &cost_delta.proposed_estimate,
        &budget_evaluation,
        waivers,
        false,
        true,
    );
    let proposed_review = match registry {
        Some(reg) => evaluate_guardrails_with_catalog(&proposed_doc, review_opts, reg)?,
        None => evaluate_guardrails(&proposed_doc, review_opts)?,
    };
    let iac_proposal = propose_diagram_to_iac_patch(current_doc, &proposed_doc)?;
    Ok(PatchGuardrailPreview {
        committed: false,
        proposed_review,
        cost_delta,
        budget_evaluation,
        iac_proposal,
    })
}

pub(super) fn preview_finding_autofix_impl(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    finding_id: &str,
    policy_budget_usd: Option<f64>,
    request_budget_usd: Option<f64>,
    now_epoch_secs: u64,
    cancel: &dyn CancellationCheck,
) -> Result<FindingAutoFixPreview, ApplicationError> {
    if cancel.is_cancelled() {
        return Err(ApplicationError::Port(PortError::cancelled()));
    }
    let eff_budget = resolve_effective_monthly_budget_usd(policy_budget_usd, request_budget_usd)?;
    let edit_gate_fingerprint = fingerprint_topology(doc)?;
    let baseline_pricing = estimate_architecture_cost_offline(doc, None)?;
    let baseline_cov = evaluate_budget_against_pricing(&baseline_pricing, eff_budget);
    let review_opts = review_opts_from_eval(
        now_epoch_secs,
        eff_budget,
        &baseline_pricing,
        &baseline_cov,
        Vec::new(),
        false,
        false,
    );
    let auto_fix = propose_finding_autofix_with_catalog(doc, finding_id, &review_opts, registry)?;
    let proposed_document = canonicalize_document(&apply_patch_preview_doc(doc, &auto_fix.patch)?);
    let guardrail_preview = preview_patch_guardrails_impl(
        doc,
        &auto_fix.patch,
        policy_budget_usd,
        request_budget_usd,
        Vec::new(),
        now_epoch_secs,
        Some(registry),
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

pub(super) fn review_opts_from_eval(
    now_epoch_secs: u64,
    monthly_budget_usd: Option<f64>,
    pricing: &PricingReport,
    eval: &BudgetEstimateEvaluation,
    waivers: Vec<PolicyWaiver>,
    include_not_applicable: bool,
    strict_guardrails: bool,
) -> ReviewOptions {
    ReviewOptions {
        now_epoch_secs,
        monthly_budget_usd,
        estimated_monthly_usd: Some(pricing.total_monthly_usd_est),
        unpriced_node_ids: eval.coverage.missing_node_ids.clone(),
        waivers,
        include_not_applicable,
        strict_guardrails,
    }
}

pub(super) fn apply_patch_preview_doc(
    doc: &ArchitectureDocument,
    patch: &TopologyPatch,
) -> Result<ArchitectureDocument, ApplicationError> {
    match apply_topology_patch(doc, patch)? {
        PatchApplyOutcome::Applied { document, .. } => Ok(*document),
        PatchApplyOutcome::Conflict { conflict } => Err(ApplicationError::Conflict {
            code: "PATCH_CONFLICT",
            message: format!("[{}] {}", conflict.code, conflict.message),
        }),
    }
}

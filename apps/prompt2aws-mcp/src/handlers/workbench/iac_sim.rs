//! Offline Terraform HCL generation/validation, IaC/CFN import previews, pricing, and simulation MCP tools.

use std::collections::BTreeMap;

use p2a_application::{
    build_simulation_config, evaluate_budget_against_pricing, resolve_effective_monthly_budget_usd,
    CloudPricingFacade, DocumentQueries, GovernanceDriftFacade, IacTargetFormat,
    PricingEstimateOptions, PricingWhatIfNodeOverride, ProposalSubtype, ProposalWorkflowFacade,
    RenderArchitectureRequest, SimulationConfigInput, WorkloadPreset,
};
use p2a_ports::{ApprovalActor, CancellationCheck};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde_json::{json, Value};

use crate::budget::whitelist_provenance;
use crate::handlers::analysis::resolve_document_or_proposal_target;
use crate::handlers::proposal_store::{
    open_document_or_not_found, persist_typed_proposal_record, ProposalPersistenceDeps,
    TypedProposalRecordInput,
};
use crate::rpc_framing::{unix_now_secs, ToolExecError};
use crate::state::{McpEntropyView, McpPolicyView};
use crate::tools::{
    EstimatePricingArgs, GenerateTerraformArgs, IacFormatArg, ImportCloudFormationPreviewArgs,
    ImportIacPreviewArgs, RunSimulationArgs, ValidateIacArgs,
};

/// Narrow dependencies for IaC/CFN import preview tools (`S4-2`).
pub(crate) struct IacImportPreviewDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub proposals: ProposalWorkflowFacade<'a>,
    pub governance_drift: GovernanceDriftFacade<'a>,
    pub policy_guard: McpPolicyView<'a>,
    pub nonce_source: McpEntropyView<'a>,
    pub actor: &'a ApprovalActor,
}

struct PersistIacPreviewInput<'a> {
    subtype: ProposalSubtype,
    subtype_str: &'a str,
    doc: ArchitectureDocument,
    source_kind: String,
    warnings_val: Value,
    preview_val: Value,
    source_id: &'a str,
}

pub(crate) fn generate_terraform(
    queries: &DocumentQueries<'_>,
    governance_drift: &GovernanceDriftFacade<'_>,
    args: GenerateTerraformArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let mut vopts = RenderArchitectureRequest::default().validator_options;
    vopts.strict_aws = args.strict_aws;
    let target_format = args
        .format
        .map_or(IacTargetFormat::Terraform, IacFormatArg::into_target_format);
    let bundle = governance_drift
        .generate_iac_bundle(&doc, args.page_id.as_deref(), target_format, vopts)
        .map_err(ToolExecError::from_app_err)?;
    Ok(json!({
        "requires_approval": bundle.requires_approval,
        "format": format!("{target_format:?}"),
        "bundle": bundle
    }))
}

fn validate_and_resolve_pricing(
    queries: &DocumentQueries<'_>,
    proposals: &ProposalWorkflowFacade<'_>,
    policy_guard: McpPolicyView<'_>,
    args: EstimatePricingArgs,
) -> Result<ValidatedPricingInput, ToolExecError> {
    let (doc, source_kind, proposal_id) = resolve_document_or_proposal_target(
        queries,
        proposals,
        args.document_id.as_deref(),
        args.proposal_id.as_deref(),
    )?;
    let policy = policy_guard.effective_policy();
    let eff_budget = resolve_effective_monthly_budget_usd(
        policy.governance_monthly_budget_usd,
        args.monthly_budget_usd,
    )
    .map_err(ToolExecError::from_app_err)?;
    let mut overrides = BTreeMap::new();
    for item in &args.what_if_overrides {
        let nid = item.node_id.trim().to_string();
        if nid.is_empty() {
            return Err(ToolExecError::invalid_input(
                "INVALID_WHAT_IF",
                "what_if_overrides node_id must not be empty",
            ));
        }
        if let Some(q) = item.quantity {
            if !q.is_finite() || !(0.0..=10_000.0).contains(&q) {
                return Err(ToolExecError::invalid_input(
                    "INVALID_WHAT_IF",
                    "what_if_overrides quantity must be finite and within 0.0..=10000.0",
                ));
            }
        }
        overrides.insert(
            nid,
            PricingWhatIfNodeOverride {
                sku: item.sku.clone(),
                quantity: item.quantity,
            },
        );
    }
    let options = PricingEstimateOptions {
        region: args.region,
        page_id: args.page_id,
        what_if_overrides: overrides,
        workload_preset: WorkloadPreset::from_str_opt(args.workload_preset.as_deref()),
        force_refresh: args.force_refresh,
    };
    Ok(ValidatedPricingInput {
        doc,
        source_kind,
        proposal_id,
        eff_budget,
        options,
        online: args.online,
        profile: args.profile,
    })
}

struct ValidatedPricingInput {
    doc: ArchitectureDocument,
    source_kind: &'static str,
    proposal_id: Option<String>,
    eff_budget: Option<f64>,
    options: PricingEstimateOptions,
    online: bool,
    profile: Option<String>,
}

fn finalize_pricing_response(
    input: ValidatedPricingInput,
    report: p2a_application::PricingReport,
) -> Value {
    let budget_eval = evaluate_budget_against_pricing(&report, input.eff_budget);
    json!({
        "document_id": input.doc.meta.id,
        "source_kind": input.source_kind,
        "proposal_id": input.proposal_id,
        "pricing": report,
        "effective_monthly_budget_usd": budget_eval.effective_monthly_budget_usd,
        "estimate_status": budget_eval.estimate_status,
        "budget_evaluation": budget_eval,
        "monthly_budget_estimate_enforced": budget_eval.monthly_budget_estimate_enforced,
        "monthly_budget_enforced": budget_eval.monthly_budget_enforced
    })
}

/// Zero-mutation offline pricing evaluation for `resources/read` (`p2a://documents/{id}/pricing`).
pub(crate) fn estimate_pricing_offline(
    queries: &DocumentQueries<'_>,
    proposals: &ProposalWorkflowFacade<'_>,
    pricing: &CloudPricingFacade<'_>,
    policy_guard: McpPolicyView<'_>,
    args: EstimatePricingArgs,
) -> Result<Value, ToolExecError> {
    let input = validate_and_resolve_pricing(queries, proposals, policy_guard, args)?;
    let report = pricing
        .estimate_offline_with_options(&input.doc, &input.options)
        .map_err(ToolExecError::from_app_err)?;
    Ok(finalize_pricing_response(input, report))
}

pub(crate) async fn estimate_pricing(
    queries: &DocumentQueries<'_>,
    proposals: &ProposalWorkflowFacade<'_>,
    pricing: &CloudPricingFacade<'_>,
    policy_guard: McpPolicyView<'_>,
    args: EstimatePricingArgs,
    cancel: &dyn CancellationCheck,
) -> Result<Value, ToolExecError> {
    let input = validate_and_resolve_pricing(queries, proposals, policy_guard, args)?;
    let report = if input.online {
        let outcome = pricing
            .estimate_online_cost_with_profile(
                &input.doc,
                &input.options,
                input.profile.clone(),
                cancel,
            )
            .await
            .map_err(ToolExecError::from_app_err)?;
        outcome.report
    } else {
        pricing
            .estimate_offline_with_options(&input.doc, &input.options)
            .map_err(ToolExecError::from_app_err)?
    };
    Ok(finalize_pricing_response(input, report))
}

pub(crate) fn run_simulation(
    queries: &DocumentQueries<'_>,
    governance_drift: &GovernanceDriftFacade<'_>,
    args: RunSimulationArgs,
    cancel: &dyn CancellationCheck,
) -> Result<Value, ToolExecError> {
    let mut node_overrides = std::collections::BTreeMap::new();
    for item in args.node_overrides {
        let nid = item.node_id.trim().to_string();
        if nid.is_empty() {
            return Err(ToolExecError::invalid_input(
                "INVALID_SIM_CONFIG",
                "node_overrides node_id must not be empty",
            ));
        }
        let profile = item
            .into_node_sim_profile()
            .map_err(|msg| ToolExecError::invalid_input("INVALID_SIM_CONFIG", msg))?;
        node_overrides.insert(nid, profile);
    }
    let cfg = build_simulation_config(SimulationConfigInput {
        page_id: args.page_id,
        seed: args.seed,
        initial_requests: args.initial_requests,
        max_events: args.max_events,
        target_rps: args.target_rps,
        burst_multiplier: args.burst_multiplier,
        include_control_flow: args.include_control_flow.unwrap_or(false),
        routing_mode: args.routing_mode.map(|m| m.as_str().to_string()),
        node_overrides,
    })
    .map_err(ToolExecError::from_app_err)?;
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let outcome = governance_drift
        .simulate_architecture(&doc, &cfg, Default::default(), cancel)
        .map_err(ToolExecError::from_app_err)?;
    Ok(json!({
        "simulation": outcome.run,
        "provenance": whitelist_provenance(json!(outcome.provenance))
    }))
}

pub(crate) fn validate_iac(
    queries: &DocumentQueries<'_>,
    governance_drift: &GovernanceDriftFacade<'_>,
    args: ValidateIacArgs,
) -> Result<Value, ToolExecError> {
    let mut files = BTreeMap::new();
    if let Some(hcl) = args.hcl_content {
        files.insert("main.tf".to_string(), hcl);
    } else if let Some(doc_id) = args.document_id {
        let doc = open_document_or_not_found(queries, &doc_id)?;
        let bundle = governance_drift
            .generate_iac_bundle(
                &doc,
                args.page_id.as_deref(),
                Default::default(),
                Default::default(),
            )
            .map_err(ToolExecError::from_app_err)?;
        files.extend(bundle.files);
    } else {
        return Err(ToolExecError::invalid_input(
            "MISSING_IAC_INPUT",
            "provide either 'hcl_content' or 'document_id' to p2a_validate_iac",
        ));
    }
    let report = governance_drift.validate_hcl_offline(&files);
    Ok(json!({
        "files_validated": files.len(),
        "report": report
    }))
}

pub(crate) fn import_iac_preview(
    deps: IacImportPreviewDeps<'_>,
    args: ImportIacPreviewArgs,
) -> Result<Value, ToolExecError> {
    let source_id = args
        .source_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "mcp-iac".to_string());
    let preview = deps
        .governance_drift
        .import_iac_preview(args.source_kind.as_str(), &source_id, &args.content)
        .map_err(ToolExecError::from_app_err)?;
    let preview_val = serde_json::to_value(&preview).unwrap_or(Value::Null);
    let source_kind = preview.source_kind.clone();
    let warnings_val = serde_json::to_value(&preview.warnings).unwrap_or(Value::Null);
    persist_iac_preview_response(
        &deps,
        PersistIacPreviewInput {
            subtype: ProposalSubtype::ImportIac,
            subtype_str: "import_iac",
            doc: preview.document,
            source_kind,
            warnings_val,
            preview_val,
            source_id: &source_id,
        },
    )
}

pub(crate) fn import_cfn_preview(
    deps: IacImportPreviewDeps<'_>,
    args: ImportCloudFormationPreviewArgs,
) -> Result<Value, ToolExecError> {
    let source_id = args
        .source_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "mcp-cfn".to_string());
    let preview = deps
        .governance_drift
        .import_iac_preview("cloudformation", &source_id, &args.template_content)
        .map_err(ToolExecError::from_app_err)?;
    let preview_val = serde_json::to_value(&preview).unwrap_or(Value::Null);
    let source_kind = preview.source_kind.clone();
    let warnings_val = serde_json::to_value(&preview.warnings).unwrap_or(Value::Null);
    persist_iac_preview_response(
        &deps,
        PersistIacPreviewInput {
            subtype: ProposalSubtype::ImportCfn,
            subtype_str: "import_cfn",
            doc: preview.document,
            source_kind,
            warnings_val,
            preview_val,
            source_id: &source_id,
        },
    )
}

fn persist_iac_preview_response(
    deps: &IacImportPreviewDeps<'_>,
    input: PersistIacPreviewInput<'_>,
) -> Result<Value, ToolExecError> {
    let now = unix_now_secs();
    let validation = deps
        .queries
        .validate_document(&input.doc, Default::default());
    let doc_id = input.doc.meta.id.clone();
    let (proposal_id, expires_at, persisted_status) = if !validation.has_errors() {
        let fp = fingerprint_topology(&input.doc).unwrap_or_else(|_| "empty_topo".to_string());
        let persist_deps = ProposalPersistenceDeps {
            proposals: deps.proposals.clone(),
            nonce_source: deps.nonce_source,
            actor: deps.actor,
        };
        let summary = format!("IaC import preview ({})", input.source_id);
        let (pid, exp) = persist_typed_proposal_record(
            &persist_deps,
            TypedProposalRecordInput {
                subtype: input.subtype,
                is_pre_document_draft: true,
                base_doc_id: &doc_id,
                base_rev: 0,
                base_fp: &fp,
                candidate: input.doc,
                diff_val: json!({
                    "source_id": input.source_id,
                    "source_kind": input.source_kind,
                    "warnings": input.warnings_val
                }),
                summary: &summary,
                now,
            },
        )?;
        (Some(pid), exp, "pending_approval")
    } else {
        (None, None, "validation_failed")
    };

    let review_handoff = proposal_id
        .as_deref()
        .map(|pid| deps.policy_guard.build_review_handoff(Some(&doc_id), pid));
    Ok(json!({
        "status": persisted_status,
        "committed": false,
        "requires_approval": true,
        "proposal_id": proposal_id,
        "proposal_subtype": proposal_id.as_ref().map(|_| input.subtype_str),
        "state_revision": proposal_id.as_ref().map(|_| 0u64),
        "expires_at_epoch_secs": expires_at,
        "validation_errors": validation.errors().count(),
        "preview": input.preview_val,
        "review_handoff": review_handoff
    }))
}

//! Offline Terraform HCL generation/validation, IaC/CFN import previews, pricing, and simulation MCP tools.

use std::collections::BTreeMap;

use p2a_application::{
    evaluate_budget_against_pricing, resolve_effective_monthly_budget_usd, IacTargetFormat,
    PricingEstimateOptions, PricingWhatIfNodeOverride, ProposalSubtype, RenderArchitectureRequest,
};
use p2a_ports::CancellationCheck;
use p2a_schema::fingerprint_topology;
use p2a_schema::profiles::SimulationMode;
use serde_json::{json, Value};

use crate::protocol::budget::whitelist_provenance;
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{
    EstimatePricingArgs, GenerateTerraformArgs, IacFormatArg, ImportCloudFormationPreviewArgs,
    ImportIacPreviewArgs, RunSimulationArgs, ValidateIacArgs,
};

impl McpExecutionContext {
    pub(crate) fn tool_generate_terraform(
        &self,
        args: GenerateTerraformArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let mut vopts = RenderArchitectureRequest::default().validator_options;
        vopts.strict_aws = args.strict_aws;
        let target_format = args
            .format
            .map_or(IacTargetFormat::Terraform, IacFormatArg::into_target_format);
        let bundle = self
            .shared
            .services
            .iac
            .generate_iac_bundle(&doc, args.page_id.as_deref(), target_format, vopts)
            .map_err(ToolExecError::from_app_err)?;
        Ok(json!({
            "requires_approval": bundle.requires_approval,
            "format": format!("{target_format:?}"),
            "bundle": bundle
        }))
    }

    pub(crate) fn tool_estimate_pricing(
        &self,
        args: EstimatePricingArgs,
    ) -> Result<Value, ToolExecError> {
        let (doc, source_kind, proposal_id) = self.resolve_document_or_proposal_target(
            args.document_id.as_deref(),
            args.proposal_id.as_deref(),
        )?;
        let policy = self.effective_policy();
        let eff_budget = resolve_effective_monthly_budget_usd(
            policy.governance_monthly_budget_usd,
            args.monthly_budget_usd,
        )
        .map_err(ToolExecError::from_app_err)?;
        let mut overrides = BTreeMap::new();
        for item in args.what_if_overrides {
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
                    sku: item.sku,
                    quantity: item.quantity,
                },
            );
        }
        let report = self
            .shared
            .services
            .pricing
            .estimate_offline_with_options(
                &doc,
                &PricingEstimateOptions {
                    region: args.region,
                    page_id: args.page_id,
                    what_if_overrides: overrides,
                },
            )
            .map_err(ToolExecError::from_app_err)?;
        let budget_eval = evaluate_budget_against_pricing(&report, eff_budget);
        Ok(json!({
            "document_id": doc.meta.id,
            "source_kind": source_kind,
            "proposal_id": proposal_id,
            "pricing": report,
            "effective_monthly_budget_usd": budget_eval.effective_monthly_budget_usd,
            "estimate_status": budget_eval.estimate_status,
            "budget_evaluation": budget_eval,
            "monthly_budget_estimate_enforced": budget_eval.monthly_budget_estimate_enforced,
            "monthly_budget_enforced": budget_eval.monthly_budget_enforced
        }))
    }

    pub(crate) fn tool_run_simulation(
        &self,
        args: RunSimulationArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let cfg = serde_json::from_value(json!({
            "page_id": args.page_id,
            "seed": args.seed.unwrap_or(42),
            "initial_requests": args.initial_requests.unwrap_or(200).clamp(1, 50_000),
            "max_events": args.max_events.unwrap_or(50_000).clamp(1, 500_000),
            "mode": SimulationMode::Pure,
        }))
        .map_err(|e| ToolExecError::invalid_input("INVALID_SIM_CONFIG", e.to_string()))?;
        let outcome = self
            .shared
            .services
            .simulation
            .simulate_architecture(&doc, &cfg, Default::default(), cancel)
            .map_err(ToolExecError::from_app_err)?;
        Ok(json!({
            "simulation": outcome.run,
            "provenance": whitelist_provenance(json!(outcome.provenance))
        }))
    }

    pub(crate) fn tool_validate_iac(&self, args: ValidateIacArgs) -> Result<Value, ToolExecError> {
        let mut files = BTreeMap::new();
        if let Some(hcl) = args.hcl_content {
            files.insert("main.tf".to_string(), hcl);
        } else if let Some(doc_id) = args.document_id {
            let doc = self.open_document_or_not_found(&doc_id)?;
            let bundle = self
                .shared
                .services
                .iac
                .generate_terraform_bundle(&doc, args.page_id.as_deref(), Default::default())
                .map_err(ToolExecError::from_app_err)?;
            files.extend(bundle.files);
        } else {
            return Err(ToolExecError::invalid_input(
                "MISSING_IAC_INPUT",
                "provide either 'hcl_content' or 'document_id' to p2a_validate_iac",
            ));
        }
        let report = self.shared.services.iac.validate_hcl_offline(&files);
        Ok(json!({
            "files_validated": files.len(),
            "report": report
        }))
    }

    pub(crate) fn tool_import_iac_preview(
        &self,
        args: ImportIacPreviewArgs,
    ) -> Result<Value, ToolExecError> {
        let source_id = args
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-iac".to_string());
        let preview = self
            .shared
            .services
            .governance
            .import_iac_preview(args.source_kind.as_str(), &source_id, &args.content)
            .map_err(ToolExecError::from_app_err)?;
        let preview_val = serde_json::to_value(&preview).unwrap_or(Value::Null);
        let source_kind = preview.source_kind.clone();
        let warnings_val = serde_json::to_value(&preview.warnings).unwrap_or(Value::Null);
        self.persist_iac_preview_response(
            ProposalSubtype::ImportIac,
            "import_iac",
            preview.document,
            source_kind,
            warnings_val,
            preview_val,
            &source_id,
        )
    }

    pub(crate) fn tool_import_cfn_preview(
        &self,
        args: ImportCloudFormationPreviewArgs,
    ) -> Result<Value, ToolExecError> {
        let source_id = args
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-cfn".to_string());
        let preview = self
            .shared
            .services
            .governance
            .import_iac_preview("cloudformation", &source_id, &args.template_content)
            .map_err(ToolExecError::from_app_err)?;
        let preview_val = serde_json::to_value(&preview).unwrap_or(Value::Null);
        let source_kind = preview.source_kind.clone();
        let warnings_val = serde_json::to_value(&preview.warnings).unwrap_or(Value::Null);
        self.persist_iac_preview_response(
            ProposalSubtype::ImportCfn,
            "import_cfn",
            preview.document,
            source_kind,
            warnings_val,
            preview_val,
            &source_id,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn persist_iac_preview_response(
        &self,
        subtype: ProposalSubtype,
        subtype_str: &str,
        doc: p2a_schema::ArchitectureDocument,
        source_kind: String,
        warnings_val: Value,
        preview_val: Value,
        source_id: &str,
    ) -> Result<Value, ToolExecError> {
        let now = unix_now_secs();
        let validation = self
            .shared
            .services
            .validator
            .validate_document_default(&doc);
        let doc_id = doc.meta.id.clone();
        let (proposal_id, expires_at, persisted_status) = if !validation.has_errors() {
            let fp = fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
            let (pid, exp) = self.persist_typed_proposal_record(
                subtype,
                true,
                &doc_id,
                0,
                &fp,
                doc,
                json!({
                    "source_id": source_id,
                    "source_kind": source_kind,
                    "warnings": warnings_val
                }),
                &format!("IaC import preview ({source_id})"),
                now,
            )?;
            (Some(pid), exp, "pending_approval")
        } else {
            (None, None, "validation_failed")
        };

        let review_handoff = proposal_id
            .as_deref()
            .map(|pid| self.build_review_handoff(Some(&doc_id), pid));
        Ok(json!({
            "status": persisted_status,
            "committed": false,
            "requires_approval": true,
            "proposal_id": proposal_id,
            "proposal_subtype": proposal_id.as_ref().map(|_| subtype_str),
            "state_revision": proposal_id.as_ref().map(|_| 0u64),
            "expires_at_epoch_secs": expires_at,
            "validation_errors": validation.errors().count(),
            "preview": preview_val,
            "review_handoff": review_handoff
        }))
    }
}

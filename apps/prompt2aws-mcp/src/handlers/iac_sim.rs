//! Offline Terraform HCL generation/validation, IaC/CFN import previews, pricing, and simulation MCP tools.

use std::collections::BTreeMap;

use p2a_application::RenderArchitectureRequest;
use p2a_ports::CancellationCheck;
use p2a_schema::profiles::SimulationMode;
use serde_json::{json, Value};

use crate::protocol::budget::whitelist_provenance;
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpSession;
use crate::tools::{
    EstimatePricingArgs, GenerateTerraformArgs, ImportCloudFormationPreviewArgs,
    ImportIacPreviewArgs, RunSimulationArgs, ValidateIacArgs,
};

impl McpSession {
    pub(crate) fn tool_generate_terraform(
        &self,
        args: GenerateTerraformArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let mut vopts = RenderArchitectureRequest::default().validator_options;
        vopts.strict_aws = args.strict_aws;
        let bundle = self
            .services
            .iac
            .generate_terraform_bundle(&doc, args.page_id.as_deref(), vopts)
            .map_err(ToolExecError::from_app_err)?;
        self.audit(
            Some(&doc.meta.id),
            "mcp_generate_terraform",
            "preview_ready",
            json!({ "mapped_count": bundle.mapped_resources.len() }),
            unix_now_secs(),
        )?;
        Ok(json!({
            "requires_approval": bundle.requires_approval,
            "bundle": bundle
        }))
    }

    pub(crate) fn tool_estimate_pricing(
        &self,
        args: EstimatePricingArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let report = self
            .services
            .pricing
            .estimate_offline(&doc, args.region.as_deref())
            .map_err(ToolExecError::from_app_err)?;
        Ok(json!({ "pricing": report }))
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
        let report = self.services.iac.validate_hcl_offline(&files);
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
            .services
            .governance
            .import_iac_preview(&args.source_kind, &source_id, &args.content)
            .map_err(ToolExecError::from_app_err)?;
        Ok(json!({
            "requires_approval": true,
            "preview": preview
        }))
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
            .services
            .governance
            .import_iac_preview("cloudformation", &source_id, &args.template_content)
            .map_err(ToolExecError::from_app_err)?;
        Ok(json!({
            "requires_approval": true,
            "preview": preview
        }))
    }
}

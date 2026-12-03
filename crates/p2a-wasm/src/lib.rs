//! Pure WebAssembly entrypoint (`crates/p2a-wasm`) exposing the single `prompt2aws` Rust core
//! directly to browsers with zero backend, zero network by default, and strict input budgets.

use std::collections::BTreeMap;

use p2a_application::{
    estimate_architecture_cost_offline, ArchitectureGovernanceService, ExportArchitectureRequest,
    ExportArchitectureService, ExportFormat, LayoutService, NoIconAssets,
    RenderArchitectureRequest,
};
use p2a_catalog::CatalogRegistry;
use p2a_drift::SourceOfTruthPolicy;
use p2a_iac::{generate_terraform_bundle, validate_hcl_files};
use p2a_ports::NeverCancelled;
use p2a_schema::parse_yaml;
use p2a_simulation::{simulate_architecture, SimulationConfig};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde_json::json;

/// Strict browser input size ceiling (`1 MiB`) preventing DoS in client-side WASM.
pub const MAX_WASM_INPUT_BYTES: usize = 1024 * 1024;
pub const WASM_CONTRACT_VERSION: &str = "p2a-wasm/1";

const SAMPLE_AWS_WORKLOAD: &str =
    include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SAMPLE_LOGICAL_ARCH: &str =
    include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");
const SAMPLE_SHORTHAND: &str =
    include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");

/// Returns one of the built-in Golden AWS `.p2a.yaml` fixtures for offline WASM demos.
pub fn sample_yaml(sample_id: &str) -> &'static str {
    match sample_id.trim().to_ascii_lowercase().as_str() {
        "logical_architecture" | "logical" => SAMPLE_LOGICAL_ARCH,
        "shorthand_single_page" | "shorthand" => SAMPLE_SHORTHAND,
        _ => SAMPLE_AWS_WORKLOAD,
    }
}

fn check_budget(yaml: &str) -> Result<(), String> {
    if yaml.len() > MAX_WASM_INPUT_BYTES {
        return Err(format!(
            "WASM input exceeds max budget ({} > {MAX_WASM_INPUT_BYTES} bytes)",
            yaml.len()
        ));
    }
    Ok(())
}

fn err_envelope(code: &str, message: &str) -> String {
    json!({
        "ok": false,
        "contract_version": WASM_CONTRACT_VERSION,
        "code": code,
        "message": message
    })
    .to_string()
}

/// Validates a `.p2a.yaml` document and returns a canonical JSON validation envelope.
pub fn validate_yaml_json(yaml: &str, strict_aws: bool) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    let registry = match CatalogRegistry::from_embedded() {
        Ok(r) => r,
        Err(err) => return err_envelope("WASM_CATALOG_ERROR", &err.to_string()),
    };
    let report = ArchitectureValidator::new(&registry).validate(
        &doc,
        ValidatorOptions {
            strict_aws,
            ..Default::default()
        },
    );
    json!({
        "ok": !report.has_errors(),
        "contract_version": WASM_CONTRACT_VERSION,
        "has_errors": report.has_errors(),
        "issues": report.issues
    })
    .to_string()
}

/// Validates and lays out a `.p2a.yaml` document, returning canonical `LayoutResult` JSON.
pub fn layout_yaml_json(yaml: &str, page_id: Option<&str>) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    let registry = match CatalogRegistry::from_embedded() {
        Ok(r) => r,
        Err(err) => return err_envelope("WASM_CATALOG_ERROR", &err.to_string()),
    };
    let res = match LayoutService::new(&registry).render_architecture(
        &doc,
        &RenderArchitectureRequest {
            page_id: page_id.map(str::to_string),
            ..Default::default()
        },
    ) {
        Ok(r) => r,
        Err(err) => return err_envelope(err.error_code(), &err.to_string()),
    };
    json!({
        "ok": true,
        "contract_version": WASM_CONTRACT_VERSION,
        "validation": res.validation,
        "layouts": res.layouts
    })
    .to_string()
}

/// Exports pure SVG (zero `<foreignObject>`) or Draw.io XML directly in browser WASM.
pub fn export_yaml_json(yaml: &str, format: &str, page_id: Option<&str>) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let fmt = match format.trim().to_ascii_lowercase().as_str() {
        "svg" => ExportFormat::Svg,
        "drawio" => ExportFormat::Drawio,
        "mermaid" => ExportFormat::Mermaid,
        other => {
            return err_envelope(
                "WASM_UNSUPPORTED_FORMAT",
                &format!("WASM export supports svg|drawio|mermaid, got '{other}'"),
            );
        }
    };
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    let registry = match CatalogRegistry::from_embedded() {
        Ok(r) => r,
        Err(err) => return err_envelope("WASM_CATALOG_ERROR", &err.to_string()),
    };
    let res = match ExportArchitectureService::new(&registry).export(
        &doc,
        &ExportArchitectureRequest {
            format: fmt,
            page_id: page_id.map(str::to_string),
            ..Default::default()
        },
        &NoIconAssets,
    ) {
        Ok(r) => r,
        Err(err) => return err_envelope(err.error_code(), &err.to_string()),
    };
    let text = res.output.as_str().unwrap_or_default();
    json!({
        "ok": true,
        "contract_version": WASM_CONTRACT_VERSION,
        "format": res.output.format,
        "fidelity": res.output.fidelity,
        "provenance": res.output.provenance,
        "data": text
    })
    .to_string()
}

/// Generates offline deterministic Terraform HCL preview JSON directly in WASM.
pub fn generate_terraform_yaml_json(yaml: &str) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    let registry = match CatalogRegistry::from_embedded() {
        Ok(r) => r,
        Err(err) => return err_envelope("WASM_CATALOG_ERROR", &err.to_string()),
    };
    match generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default()) {
        Ok(bundle) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "bundle": bundle
        })
        .to_string(),
        Err(err) => err_envelope("WASM_IAC_ERROR", &err.to_string()),
    }
}

/// Runs deterministic offline cost estimation in WASM.
pub fn estimate_cost_yaml_json(yaml: &str, region: Option<&str>) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    match estimate_architecture_cost_offline(&doc, region) {
        Ok(report) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "report": report
        })
        .to_string(),
        Err(msg) => err_envelope("WASM_PRICING_ERROR", &msg),
    }
}

/// Runs bounded, seeded pure discrete-event simulation in WASM.
pub fn simulate_yaml_json(yaml: &str, seed: u64, max_events: u64) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    match simulate_architecture(
        &doc,
        &SimulationConfig {
            seed,
            max_events,
            ..Default::default()
        },
        &NeverCancelled,
    ) {
        Ok(run) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "run": run
        })
        .to_string(),
        Err(err) => err_envelope("WASM_SIM_ERROR", &err.to_string()),
    }
}

/// Runs offline 6-pillar AWS Well-Architected + Security/Cost Guardrails review in WASM.
pub fn review_yaml_json(
    yaml: &str,
    monthly_budget_usd: Option<f64>,
    strict_guardrails: bool,
) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    let gov = ArchitectureGovernanceService::new();
    match gov.review_document(
        &doc,
        monthly_budget_usd,
        Vec::new(),
        0,
        strict_guardrails,
        false,
    ) {
        Ok(bundle) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "bundle": bundle
        })
        .to_string(),
        Err(msg) => err_envelope("WASM_REVIEW_ERROR", &msg),
    }
}

/// Generates Terraform from `.p2a.yaml` and validates it offline with pure static HCL security checks.
pub fn validate_iac_yaml_json(yaml: &str) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    let registry = match CatalogRegistry::from_embedded() {
        Ok(r) => r,
        Err(err) => return err_envelope("WASM_CATALOG_ERROR", &err.to_string()),
    };
    let bundle = match generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
    {
        Ok(b) => b,
        Err(err) => return err_envelope("WASM_IAC_ERROR", &err.to_string()),
    };
    let report = validate_hcl_files(&bundle.files);
    json!({
        "ok": report.valid,
        "contract_version": WASM_CONTRACT_VERSION,
        "report": report
    })
    .to_string()
}

/// Validates raw Terraform HCL source text offline in WASM (pure parser + static security rules).
pub fn validate_hcl_text_json(hcl: &str) -> String {
    if let Err(msg) = check_budget(hcl) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let mut files = BTreeMap::new();
    files.insert("main.tf".to_string(), hcl.to_string());
    let report = validate_hcl_files(&files);
    json!({
        "ok": report.valid,
        "contract_version": WASM_CONTRACT_VERSION,
        "report": report
    })
    .to_string()
}

/// Compares a `.p2a.yaml` architecture against Terraform HCL, `terraform show -json`, or CloudFormation/CDK offline in WASM.
pub fn compare_iac_yaml_json(
    yaml: &str,
    source_kind: &str,
    source_id: &str,
    content: &str,
) -> String {
    if let Err(msg) = check_budget(yaml) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    if let Err(msg) = check_budget(content) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let doc = match parse_yaml(yaml) {
        Ok(d) => d,
        Err(err) => return err_envelope("WASM_PARSE_ERROR", &err.to_string()),
    };
    let gov = ArchitectureGovernanceService::new();
    match gov.compare_diagram_against_iac(
        &doc,
        source_kind,
        source_id,
        content,
        SourceOfTruthPolicy::ManualApprovalMerge,
        "wasm-offline",
    ) {
        Ok(comparison) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "comparison": comparison
        })
        .to_string(),
        Err(msg) => err_envelope("WASM_DRIFT_ERROR", &msg),
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_exports {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    pub fn wasm_validate_yaml(yaml: &str, strict_aws: bool) -> String {
        crate::validate_yaml_json(yaml, strict_aws)
    }

    #[wasm_bindgen]
    pub fn wasm_layout_yaml(yaml: &str, page_id: Option<String>) -> String {
        crate::layout_yaml_json(yaml, page_id.as_deref())
    }

    #[wasm_bindgen]
    pub fn wasm_export_yaml(yaml: &str, format: &str, page_id: Option<String>) -> String {
        crate::export_yaml_json(yaml, format, page_id.as_deref())
    }

    #[wasm_bindgen]
    pub fn wasm_generate_terraform(yaml: &str) -> String {
        crate::generate_terraform_yaml_json(yaml)
    }

    #[wasm_bindgen]
    pub fn wasm_estimate_cost(yaml: &str, region: Option<String>) -> String {
        crate::estimate_cost_yaml_json(yaml, region.as_deref())
    }

    #[wasm_bindgen]
    pub fn wasm_simulate_yaml(yaml: &str, seed: u64, max_events: u64) -> String {
        crate::simulate_yaml_json(yaml, seed, max_events)
    }

    #[wasm_bindgen]
    pub fn wasm_review_yaml(
        yaml: &str,
        monthly_budget_usd: Option<f64>,
        strict_guardrails: bool,
    ) -> String {
        crate::review_yaml_json(yaml, monthly_budget_usd, strict_guardrails)
    }

    #[wasm_bindgen]
    pub fn wasm_validate_iac(yaml: &str) -> String {
        crate::validate_iac_yaml_json(yaml)
    }

    #[wasm_bindgen]
    pub fn wasm_validate_hcl(hcl: &str) -> String {
        crate::validate_hcl_text_json(hcl)
    }

    #[wasm_bindgen]
    pub fn wasm_compare_iac(
        yaml: &str,
        source_kind: &str,
        source_id: &str,
        content: &str,
    ) -> String {
        crate::compare_iac_yaml_json(yaml, source_kind, source_id, content)
    }

    #[wasm_bindgen]
    pub fn wasm_sample_yaml(sample_id: &str) -> String {
        crate::sample_yaml(sample_id).to_string()
    }
}

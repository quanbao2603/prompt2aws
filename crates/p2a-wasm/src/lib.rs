//! Pure WebAssembly entrypoint (`crates/p2a-wasm`) exposing the single `prompt2aws` Rust core
//! directly to browsers through `p2a_application::PureAppServices` with zero backend,
//! zero network by default, and strict input budgets.

use std::collections::BTreeMap;

use p2a_application::{
    ExportArchitectureRequest, ExportFormat, IacTargetFormat, PureAppServices,
    RenderArchitectureRequest, SampleDocumentService,
};
use p2a_ports::NeverCancelled;
use p2a_schema::{
    parse_yaml, ArchitectureDocument, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
    MAX_EDGE_DESCRIPTION_BYTES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Strict browser input size ceiling (`1 MiB`) preventing DoS in client-side WASM.
pub const MAX_WASM_INPUT_BYTES: usize = 1024 * 1024;
pub const WASM_CONTRACT_VERSION: &str = "p2a-wasm/1";

/// Additive capability advertisement for the WASM core (Q2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmCapabilities {
    #[serde(default)]
    pub edge_description: bool,
    #[serde(default)]
    pub max_edge_description_bytes: usize,
}

/// Returns additive contract metadata & capabilities for the pure WASM core.
pub fn capabilities_json() -> String {
    json!({
        "ok": true,
        "contract_version": WASM_CONTRACT_VERSION,
        "schema_version": CURRENT_SCHEMA_VERSION,
        "spec_revision": CURRENT_SPEC_REVISION,
        "capabilities": WasmCapabilities {
            edge_description: true,
            max_edge_description_bytes: MAX_EDGE_DESCRIPTION_BYTES,
        }
    })
    .to_string()
}

/// Returns one of the built-in Golden AWS `.p2a.yaml` fixtures for offline WASM demos.
pub fn sample_yaml(sample_id: &str) -> &'static str {
    SampleDocumentService::resolve_sample(sample_id)
        .map(|spec| spec.raw_yaml)
        .unwrap_or(p2a_application::sample_templates::SAMPLE_AWS_WORKLOAD)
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

fn pages_metadata(doc: &ArchitectureDocument) -> Vec<Value> {
    doc.pages
        .iter()
        .map(|p| json!({ "id": p.id, "name": p.name }))
        .collect()
}

fn edge_semantics_for_pages(
    doc: &ArchitectureDocument,
    page_id: Option<&str>,
) -> BTreeMap<String, BTreeMap<String, Value>> {
    let mut by_page = BTreeMap::new();
    for page in &doc.pages {
        if page_id.is_some_and(|target| target != page.id) {
            continue;
        }
        let mut by_edge = BTreeMap::new();
        for edge in &page.topology.edges {
            let mut meta = serde_json::Map::new();
            if let Some(label) = &edge.label {
                meta.insert("label".to_string(), json!(label));
            }
            if let Some(desc) = &edge.description {
                meta.insert("description".to_string(), json!(desc));
            }
            by_edge.insert(edge.id.clone(), Value::Object(meta));
        }
        by_page.insert(page.id.clone(), by_edge);
    }
    by_page
}

fn err_envelope(code: &str, message: &str) -> String {
    err_envelope_opt(code, message, None)
}

fn err_envelope_opt(code: &str, message: &str, doc: Option<&ArchitectureDocument>) -> String {
    let mut obj = serde_json::Map::new();
    obj.insert("ok".into(), json!(false));
    obj.insert("contract_version".into(), json!(WASM_CONTRACT_VERSION));
    obj.insert("code".into(), json!(code));
    obj.insert("message".into(), json!(message));
    if let Some(d) = doc {
        obj.insert("pages".into(), json!(pages_metadata(d)));
    }
    Value::Object(obj).to_string()
}

fn pure_services() -> Result<PureAppServices, String> {
    PureAppServices::from_embedded().map_err(|err| err.to_string())
}

fn parse_doc_and_services(yaml: &str) -> Result<(ArchitectureDocument, PureAppServices), String> {
    if let Err(msg) = check_budget(yaml) {
        return Err(err_envelope("WASM_INPUT_LIMIT", &msg));
    }
    let doc = parse_yaml(yaml).map_err(|err| err_envelope("WASM_PARSE_ERROR", &err.to_string()))?;
    let services = pure_services().map_err(|msg| err_envelope("WASM_CATALOG_ERROR", &msg))?;
    Ok((doc, services))
}

/// Validates a `.p2a.yaml` document and returns a canonical JSON validation envelope.
pub fn validate_yaml_json(yaml: &str, strict_aws: bool) -> String {
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    let mut render_req = RenderArchitectureRequest::default();
    render_req.validator_options.strict_aws = strict_aws;
    let report = services
        .validator
        .validate_document(&doc, render_req.validator_options);
    json!({
        "ok": !report.has_errors(),
        "contract_version": WASM_CONTRACT_VERSION,
        "has_errors": report.has_errors(),
        "issues": report.issues,
        "pages": pages_metadata(&doc)
    })
    .to_string()
}

/// Validates and lays out a `.p2a.yaml` document, returning canonical `LayoutResult` JSON.
pub fn layout_yaml_json(yaml: &str, page_id: Option<&str>) -> String {
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    let res = match services.render_architecture(
        &doc,
        &RenderArchitectureRequest {
            page_id: page_id.map(str::to_string),
            ..Default::default()
        },
        &NeverCancelled,
    ) {
        Ok(r) => r,
        Err(err) => return err_envelope_opt(err.error_code(), &err.to_string(), Some(&doc)),
    };
    json!({
        "ok": true,
        "contract_version": WASM_CONTRACT_VERSION,
        "pages": pages_metadata(&doc),
        "edge_semantics": edge_semantics_for_pages(&doc, page_id),
        "validation": res.validation,
        "layouts": res.layouts
    })
    .to_string()
}

/// Exports pure SVG (zero `<foreignObject>`), Draw.io XML, or Mermaid directly in browser WASM.
pub fn export_yaml_json(yaml: &str, format: &str, page_id: Option<&str>) -> String {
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
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    let res = match services.export_architecture(
        &doc,
        &ExportArchitectureRequest {
            format: fmt,
            page_id: page_id.map(str::to_string),
            ..Default::default()
        },
        &NeverCancelled,
    ) {
        Ok(r) => r,
        Err(err) => return err_envelope_opt(err.error_code(), &err.to_string(), Some(&doc)),
    };
    let text = res.output.as_str().unwrap_or_default();
    json!({
        "ok": true,
        "contract_version": WASM_CONTRACT_VERSION,
        "page_id": res.layout.page_id,
        "pages": pages_metadata(&doc),
        "format": res.output.format,
        "fidelity": res.output.fidelity,
        "warnings": res.output.warnings,
        "provenance": res.output.provenance,
        "data": text
    })
    .to_string()
}

/// Generates offline deterministic Terraform HCL preview JSON directly in WASM.
pub fn generate_terraform_yaml_json(yaml: &str) -> String {
    generate_iac_yaml_json(yaml, "terraform")
}

/// Generates offline deterministic IaC (`terraform` | `cloudformation` | `cdk`) bundle JSON in WASM.
pub fn generate_iac_yaml_json(yaml: &str, format: &str) -> String {
    let target = match format.trim().to_ascii_lowercase().as_str() {
        "" | "terraform" | "tf" => IacTargetFormat::Terraform,
        "cloudformation" | "cfn" | "cfn_yaml" => IacTargetFormat::CloudFormation,
        "cdk" | "cdk_typescript" | "cdk_ts" => IacTargetFormat::CdkTypeScript,
        other => {
            return err_envelope(
                "WASM_UNSUPPORTED_FORMAT",
                &format!("WASM IaC generator supports terraform|cloudformation|cdk, got '{other}'"),
            );
        }
    };
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    match services
        .iac
        .generate_iac_bundle(&doc, None, target, Default::default())
    {
        Ok(bundle) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "format": target,
            "bundle": bundle
        })
        .to_string(),
        Err(err) => err_envelope("WASM_IAC_ERROR", &err.to_string()),
    }
}

/// Runs deterministic offline cost estimation in WASM.
pub fn estimate_cost_yaml_json(yaml: &str, region: Option<&str>) -> String {
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    match services.pricing.estimate_offline(&doc, region) {
        Ok(report) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "report": report
        })
        .to_string(),
        Err(err) => err_envelope("WASM_PRICING_ERROR", &err.to_string()),
    }
}

/// Runs bounded, seeded pure discrete-event simulation in WASM.
pub fn simulate_yaml_json(yaml: &str, seed: u64, max_events: u64) -> String {
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    let sim_config = match serde_json::from_value(json!({
        "page_id": Value::Null,
        "seed": seed,
        "initial_requests": 200u32,
        "max_events": max_events,
        "mode": "pure"
    })) {
        Ok(cfg) => cfg,
        Err(err) => return err_envelope("WASM_SIM_ERROR", &err.to_string()),
    };
    match services.simulation.simulate_architecture(
        &doc,
        &sim_config,
        Default::default(),
        &NeverCancelled,
    ) {
        Ok(outcome) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "provenance": outcome.provenance,
            "run": outcome.run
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
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    match services.governance.review_document(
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
        Err(err) => err_envelope("WASM_REVIEW_ERROR", &err.to_string()),
    }
}

/// Generates a deterministic 1-click Well-Architected Auto-Fix preview JSON in WASM (never mutates input).
pub fn preview_finding_autofix_yaml_json(yaml: &str, finding_id: &str, strict: bool) -> String {
    let _ = strict;
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    let snap = services.catalog.snapshot();
    match services.governance.preview_finding_autofix(
        &doc,
        &snap,
        finding_id,
        None,
        0,
        &NeverCancelled,
    ) {
        Ok(preview) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "requires_approval": true,
            "preview": preview
        })
        .to_string(),
        Err(err) => err_envelope(err.error_code(), &err.to_string()),
    }
}

/// Generates Terraform from `.p2a.yaml` and validates it offline with pure static HCL security checks.
pub fn validate_iac_yaml_json(yaml: &str) -> String {
    let (doc, services) = match parse_doc_and_services(yaml) {
        Ok(pair) => pair,
        Err(env) => return env,
    };
    match services
        .iac
        .generate_and_validate_offline(&doc, None, Default::default())
    {
        Ok((_bundle, report)) => json!({
            "ok": report.valid,
            "contract_version": WASM_CONTRACT_VERSION,
            "report": report
        })
        .to_string(),
        Err(err) => err_envelope("WASM_IAC_ERROR", &err.to_string()),
    }
}

/// Validates raw Terraform HCL source text offline in WASM (pure parser + static security rules).
pub fn validate_hcl_text_json(hcl: &str) -> String {
    if let Err(msg) = check_budget(hcl) {
        return err_envelope("WASM_INPUT_LIMIT", &msg);
    }
    let services = match pure_services() {
        Ok(s) => s,
        Err(msg) => return err_envelope("WASM_CATALOG_ERROR", &msg),
    };
    let mut files = BTreeMap::new();
    files.insert("main.tf".to_string(), hcl.to_string());
    let report = services.iac.validate_hcl_offline(&files);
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
    let services = match pure_services() {
        Ok(s) => s,
        Err(msg) => return err_envelope("WASM_CATALOG_ERROR", &msg),
    };
    match services.governance.compare_diagram_against_iac(
        &doc,
        source_kind,
        source_id,
        content,
        Default::default(),
        "wasm-offline",
    ) {
        Ok(comparison) => json!({
            "ok": true,
            "contract_version": WASM_CONTRACT_VERSION,
            "comparison": comparison
        })
        .to_string(),
        Err(err) => err_envelope("WASM_DRIFT_ERROR", &err.to_string()),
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
    pub fn wasm_generate_iac(yaml: &str, format: &str) -> String {
        crate::generate_iac_yaml_json(yaml, format)
    }

    #[wasm_bindgen]
    pub fn wasm_preview_finding_autofix(yaml: &str, finding_id: &str, strict: bool) -> String {
        crate::preview_finding_autofix_yaml_json(yaml, finding_id, strict)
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

    #[wasm_bindgen]
    pub fn wasm_capabilities() -> String {
        crate::capabilities_json()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_json_advertises_edge_description_and_backward_compat_defaults() {
        let raw = capabilities_json();
        let val: Value = serde_json::from_str(&raw).unwrap_or_else(|_| unreachable!());
        assert_eq!(val["ok"], true);
        assert_eq!(val["contract_version"], WASM_CONTRACT_VERSION);
        assert_eq!(val["schema_version"], CURRENT_SCHEMA_VERSION);
        assert_eq!(val["spec_revision"], CURRENT_SPEC_REVISION);
        assert_eq!(val["capabilities"]["edge_description"], true);
        assert_eq!(
            val["capabilities"]["max_edge_description_bytes"],
            MAX_EDGE_DESCRIPTION_BYTES
        );

        let old_caps: WasmCapabilities =
            serde_json::from_str("{}").unwrap_or_else(|_| unreachable!());
        assert!(!old_caps.edge_description);
        assert_eq!(old_caps.max_edge_description_bytes, 0);
    }
}

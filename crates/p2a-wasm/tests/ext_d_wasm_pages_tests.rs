//! EXT-D `p2a-wasm` multi-page metadata, `serverless_incident_remediation` sample resolution,
//! capabilities advertisement, and `Edge.description` export fidelity parity tests.

use p2a_application::SampleDocumentService;
use p2a_schema::CURRENT_SCHEMA_VERSION;
use p2a_wasm::{
    capabilities_json, export_yaml_json, layout_yaml_json, sample_yaml, validate_yaml_json,
    WASM_CONTRACT_VERSION,
};
use serde_json::Value;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const MULTI_PAGE_YAML: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "ext_d_multipage"
  title: "Multi-Page Serverless & Edge Description Test"
  default_region: "us-east-1"
pages:
  - id: "page_ingest"
    name: "Ingest Flow"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes:
        - id: "alpha_api"
          kind: "service"
          label: "Alpha Gateway"
          parent: "aws_cloud"
        - id: "alpha_queue"
          kind: "queue"
          label: "Alpha Queue"
          parent: "aws_cloud"
      edges:
        - id: "e_alpha"
          from: "alpha_api"
          to: "alpha_queue"
          label: "Enqueue Alpha Event"
          description: "Alpha API pushes validated JSON events with correlation_id to Alpha Queue."
  - id: "page_worker"
    name: "Worker Processing"
    direction: "TB"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud_w"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes:
        - id: "beta_lambda"
          kind: "service"
          label: "Beta Processor"
          parent: "aws_cloud_w"
        - id: "beta_bucket"
          kind: "service"
          label: "Beta Archive"
          parent: "aws_cloud_w"
      edges:
        - id: "e_beta"
          from: "beta_lambda"
          to: "beta_bucket"
          label: "Archive Beta Payload"
          description: "Beta Processor writes encrypted archive snapshots with AES-256."
"#;

const MULTI_PAGE_INVALID_YAML: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "ext_d_invalid_multipage"
  title: "Invalid Multi-Page Doc"
pages:
  - id: "page_one"
    name: "Broken Page One"
    topology:
      nodes:
        - id: "n1"
          kind: "service"
          label: "Node One"
      edges:
        - id: "e_broken"
          from: "n1"
          to: "missing_target"
  - id: "page_two"
    name: "Healthy Page Two"
    topology:
      nodes:
        - id: "n2"
          kind: "service"
          label: "Node Two"
"#;

#[test]
fn validate_and_layout_expose_pages_metadata_even_on_validation_or_missing_page_errors(
) -> TestResult {
    let val: Value = serde_json::from_str(&validate_yaml_json(MULTI_PAGE_YAML, false))?;
    assert_eq!(val["ok"], true);
    let pages = val["pages"].as_array().ok_or("missing pages array")?;
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0]["id"], "page_ingest");
    assert_eq!(pages[0]["name"], "Ingest Flow");
    assert_eq!(pages[1]["id"], "page_worker");
    assert_eq!(pages[1]["name"], "Worker Processing");

    // Validation errors must still expose `pages` in both validate_yaml_json and layout_yaml_json.
    let bad_val: Value = serde_json::from_str(&validate_yaml_json(MULTI_PAGE_INVALID_YAML, false))?;
    assert_eq!(bad_val["ok"], false);
    assert_eq!(bad_val["has_errors"], true);
    let bad_pages = bad_val["pages"]
        .as_array()
        .ok_or("missing pages on bad validate")?;
    assert_eq!(bad_pages.len(), 2);
    assert_eq!(bad_pages[0]["id"], "page_one");
    assert_eq!(bad_pages[1]["id"], "page_two");

    let bad_layout: Value =
        serde_json::from_str(&layout_yaml_json(MULTI_PAGE_INVALID_YAML, Some("page_one")))?;
    assert_eq!(bad_layout["ok"], false);
    assert_eq!(bad_layout["code"], "APP_VALIDATION_BLOCKED");
    assert_eq!(
        bad_layout["pages"].as_array().map(Vec::len),
        Some(2),
        "layout_yaml_json must still expose pages on validation error"
    );

    // Missing page_id error must also preserve `pages` list.
    let missing_page: Value =
        serde_json::from_str(&layout_yaml_json(MULTI_PAGE_YAML, Some("no_such_page")))?;
    assert_eq!(missing_page["ok"], false);
    assert_eq!(missing_page["pages"].as_array().map(Vec::len), Some(2));

    Ok(())
}

#[test]
fn multipage_layout_and_exports_respect_explicit_page_id_and_edge_description_fidelity(
) -> TestResult {
    // Page 0 layout + edge_semantics
    let l0: Value = serde_json::from_str(&layout_yaml_json(MULTI_PAGE_YAML, Some("page_ingest")))?;
    assert_eq!(l0["ok"], true);
    assert_eq!(l0["layouts"].as_array().map(Vec::len), Some(1));
    assert_eq!(l0["layouts"][0]["page_id"], "page_ingest");
    assert!(l0["layouts"][0]["nodes"]["alpha_api"].is_object());
    assert!(l0["layouts"][0]["nodes"]["beta_lambda"].is_null());
    assert_eq!(
        l0["edge_semantics"]["page_ingest"]["e_alpha"]["description"],
        "Alpha API pushes validated JSON events with correlation_id to Alpha Queue."
    );

    // Page 1 layout + edge_semantics
    let l1: Value = serde_json::from_str(&layout_yaml_json(MULTI_PAGE_YAML, Some("page_worker")))?;
    assert_eq!(l1["ok"], true);
    assert_eq!(l1["layouts"].as_array().map(Vec::len), Some(1));
    assert_eq!(l1["layouts"][0]["page_id"], "page_worker");
    assert!(l1["layouts"][0]["nodes"]["beta_lambda"].is_object());
    assert!(l1["layouts"][0]["nodes"]["alpha_api"].is_null());
    assert_eq!(
        l1["edge_semantics"]["page_worker"]["e_beta"]["description"],
        "Beta Processor writes encrypted archive snapshots with AES-256."
    );

    // Exports (SVG, Draw.io, Mermaid) respect explicit page_id & Edge.description fidelity
    for fmt in ["svg", "drawio", "mermaid"] {
        let e0: Value =
            serde_json::from_str(&export_yaml_json(MULTI_PAGE_YAML, fmt, Some("page_ingest")))?;
        let e1: Value =
            serde_json::from_str(&export_yaml_json(MULTI_PAGE_YAML, fmt, Some("page_worker")))?;
        assert_eq!(e0["ok"], true);
        assert_eq!(e1["ok"], true);
        assert_eq!(e0["page_id"], "page_ingest");
        assert_eq!(e1["page_id"], "page_worker");

        let d0 = e0["data"].as_str().unwrap_or_default();
        let d1 = e1["data"].as_str().unwrap_or_default();
        assert!(
            d0.contains("Alpha Gateway"),
            "{fmt} page 0 missing Alpha Gateway"
        );
        assert!(
            !d0.contains("Beta Processor"),
            "{fmt} page 0 leaked Beta Processor"
        );
        assert!(
            d1.contains("Beta Processor"),
            "{fmt} page 1 missing Beta Processor"
        );
        assert!(
            !d1.contains("Alpha Gateway"),
            "{fmt} page 1 leaked Alpha Gateway"
        );

        if fmt == "svg" {
            assert!(!d0.contains("foreignObject"));
            assert!(d0.contains("<title>Enqueue Alpha Event</title>"));
            assert!(d0.contains("<desc>Alpha API pushes validated JSON events"));
        } else if fmt == "drawio" {
            assert!(d0.contains("p2a_description=\"Alpha API pushes validated JSON events"));
        } else if fmt == "mermaid" {
            let warnings = e0["warnings"]
                .as_array()
                .ok_or("missing mermaid warnings")?;
            assert!(
                !warnings.is_empty(),
                "mermaid export must disclose Edge.description omission warning"
            );
        }
    }

    Ok(())
}

#[test]
fn serverless_sample_resolution_and_capabilities_are_wired() -> TestResult {
    assert!(SampleDocumentService::list_sample_keys().contains(&"serverless_incident_remediation"));
    for alias in [
        "serverless_incident_remediation",
        "serverless_remediation",
        "incident_remediation",
    ] {
        let yaml = sample_yaml(alias);
        assert!(yaml.contains("serverless_incident_remediation"));
        assert!(yaml.contains("WithDecryption=true"));
        assert!(yaml.contains("REQUIRED_BUCKET"));
    }

    let caps: Value = serde_json::from_str(&capabilities_json())?;
    assert_eq!(caps["ok"], true);
    assert_eq!(caps["contract_version"], WASM_CONTRACT_VERSION);
    assert_eq!(caps["schema_version"], CURRENT_SCHEMA_VERSION);
    assert_eq!(caps["capabilities"]["edge_description"], true);
    assert!(caps["capabilities"]["max_edge_description_bytes"]
        .as_u64()
        .is_some_and(|v| v >= 16_384));

    Ok(())
}

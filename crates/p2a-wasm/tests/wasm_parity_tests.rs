//! Canonical parity and input-budget tests for `p2a-wasm` (`phase-9` §1 & §4, Wave R12c).

use p2a_application::{PureAppServices, RenderArchitectureRequest};
use p2a_ports::NeverCancelled;
use p2a_schema::parse_yaml;
use p2a_wasm::{
    compare_iac_yaml_json, estimate_cost_yaml_json, export_yaml_json, generate_terraform_yaml_json,
    layout_yaml_json, review_yaml_json, sample_yaml, simulate_yaml_json, validate_hcl_text_json,
    validate_iac_yaml_json, validate_yaml_json, MAX_WASM_INPUT_BYTES,
};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn wasm_facade_matches_native_canonical_layout_and_enforces_input_budget() {
    let val: serde_json::Value = serde_json::from_str(&validate_yaml_json(GOLDEN_AWS, false))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(val["ok"], true);

    // Canonical output parity with PureAppServices
    let wasm_layout_val: serde_json::Value =
        serde_json::from_str(&layout_yaml_json(GOLDEN_AWS, Some("page_main")))
            .ok()
            .unwrap_or_else(|| unreachable!());
    assert_eq!(wasm_layout_val["ok"], true);

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let pure = PureAppServices::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let native = pure
        .render_architecture(
            &doc,
            &RenderArchitectureRequest {
                page_id: Some("page_main".to_string()),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let native_json = serde_json::to_value(&native.layouts)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(wasm_layout_val["layouts"], native_json);

    // Pure SVG export (zero <foreignObject>), Draw.io, Terraform, Pricing, Simulation all work offline.
    let svg_val: serde_json::Value =
        serde_json::from_str(&export_yaml_json(GOLDEN_AWS, "svg", Some("page_main")))
            .ok()
            .unwrap_or_else(|| unreachable!());
    assert_eq!(svg_val["ok"], true);
    let svg_text = svg_val["data"].as_str().unwrap_or_default();
    assert!(svg_text.contains("<svg "));
    assert!(!svg_text.contains("foreignObject"));

    let drawio_val: serde_json::Value =
        serde_json::from_str(&export_yaml_json(GOLDEN_AWS, "drawio", Some("page_main")))
            .ok()
            .unwrap_or_else(|| unreachable!());
    assert_eq!(drawio_val["ok"], true);
    assert!(drawio_val["data"]
        .as_str()
        .unwrap_or_default()
        .contains("<mxfile"));

    let tf_val: serde_json::Value = serde_json::from_str(&generate_terraform_yaml_json(GOLDEN_AWS))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_val["ok"], true);

    let price_val: serde_json::Value =
        serde_json::from_str(&estimate_cost_yaml_json(GOLDEN_AWS, Some("us-east-1")))
            .ok()
            .unwrap_or_else(|| unreachable!());
    assert_eq!(price_val["ok"], true);

    let sim_val: serde_json::Value =
        serde_json::from_str(&simulate_yaml_json(GOLDEN_AWS, 42, 5_000))
            .ok()
            .unwrap_or_else(|| unreachable!());
    assert_eq!(sim_val["ok"], true);
    assert!(sim_val["provenance"]["catalog_content_hash"].is_string());

    // Sample lookup works for canonical IDs and aliases.
    assert!(sample_yaml("logical_architecture").contains("schema_version"));
    assert!(sample_yaml("ha_three_tier").contains("sample_ha_three_tier"));
    assert!(sample_yaml("unknown").contains("schema_version"));

    // Oversized input rejected by WASM budget guard.
    let huge = "a".repeat(MAX_WASM_INPUT_BYTES + 16);
    let rej: serde_json::Value = serde_json::from_str(&validate_yaml_json(&huge, false))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rej["ok"], false);
    assert_eq!(rej["code"], "WASM_INPUT_LIMIT");
}

#[test]
fn wasm_eca_review_iac_validation_and_drift_match_native_core() {
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let pure = PureAppServices::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let native_review = pure
        .governance
        .review_document(&doc, Some(300.0), Vec::new(), 0, false, false)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let wasm_review: serde_json::Value =
        serde_json::from_str(&review_yaml_json(GOLDEN_AWS, Some(300.0), false))
            .ok()
            .unwrap_or_else(|| unreachable!());
    assert_eq!(wasm_review["ok"], true);
    assert_eq!(
        wasm_review["bundle"]["review"]["ruleset_hash"],
        native_review.review.ruleset_hash
    );
    assert_eq!(
        wasm_review["bundle"]["review"]["findings"]
            .as_array()
            .map(Vec::len),
        Some(native_review.review.findings.len())
    );

    let iac_val: serde_json::Value = serde_json::from_str(&validate_iac_yaml_json(GOLDEN_AWS))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(iac_val["ok"], true);
    assert_eq!(iac_val["report"]["valid"], true);

    let hostile_hcl: serde_json::Value = serde_json::from_str(&validate_hcl_text_json(
        r#"resource "aws_instance" "x" { provisioner "local-exec" { command = "id" } }"#,
    ))
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(hostile_hcl["ok"], false);

    let tf_source = r#"
resource "aws_s3_bucket" "data" {
  bucket = "demo-bucket"
}
"#;
    let drift_val: serde_json::Value = serde_json::from_str(&compare_iac_yaml_json(
        GOLDEN_AWS,
        "terraform",
        "demo-tf",
        tf_source,
    ))
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(drift_val["ok"], true);
    assert_eq!(
        drift_val["comparison"]["source_to_diagram_proposal"]["requires_approval"],
        true
    );
    assert_eq!(
        drift_val["comparison"]["diagram_to_iac_proposal"]["requires_approval"],
        true
    );
}

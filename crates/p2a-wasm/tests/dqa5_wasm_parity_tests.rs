//! DQA-5 Native vs `p2a-wasm` JSON Facade Parity Tests on
//! `fixtures/schema/serverless_incident_remediation.p2a.yaml`.
//!
//! Asserts identical deterministic validation, layout (version 2, fingerprints, options hash,
//! geometry, edge `label_lines`, quality metrics), and export (SVG, Draw.io, Mermaid) outputs
//! between native Rust core services and `p2a-wasm` JSON facades.

use p2a_application::{
    ExportArchitectureRequest, ExportFormat, PureAppServices, RenderArchitectureRequest,
};
use p2a_ports::NeverCancelled;
use p2a_schema::parse_yaml;
use p2a_wasm::{
    capabilities_json, export_yaml_json, layout_yaml_json, validate_yaml_json,
    WASM_CONTRACT_VERSION,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SERVERLESS_YAML: &str =
    include_str!("../../../fixtures/schema/serverless_incident_remediation.p2a.yaml");

#[test]
fn serverless_fixture_wasm_and_native_produce_identical_validation_layout_and_exports() -> TestResult
{
    let doc = parse_yaml(SERVERLESS_YAML)?;
    let native_services = PureAppServices::from_embedded()?;

    // 0. Capabilities advertisement check.
    let caps: serde_json::Value = serde_json::from_str(&capabilities_json())?;
    assert_eq!(caps["ok"], true);
    assert_eq!(caps["contract_version"], WASM_CONTRACT_VERSION);
    assert_eq!(caps["capabilities"]["edge_description"], true);

    // 1. Validation parity (both non-strict and strict_aws).
    for strict_aws in [false, true] {
        let mut req = RenderArchitectureRequest::default();
        req.validator_options.strict_aws = strict_aws;
        let native_report = native_services
            .validator
            .validate_document(&doc, req.validator_options);

        let wasm_raw = validate_yaml_json(SERVERLESS_YAML, strict_aws);
        let wasm_val: serde_json::Value = serde_json::from_str(&wasm_raw)?;
        assert_eq!(wasm_val["ok"], !native_report.has_errors());
        assert_eq!(wasm_val["has_errors"], native_report.has_errors());
        assert_eq!(
            wasm_val["issues"],
            serde_json::to_value(&native_report.issues)?,
            "validation issues mismatch for strict_aws={strict_aws}"
        );
        assert!(
            !native_report.has_errors(),
            "serverless fixture must have zero validation errors (strict_aws={strict_aws}): {:?}",
            native_report.issues
        );
    }

    // 2. Layout parity (both explicit page_id and None) + deterministic repeat.
    for page_opt in [Some("page_main"), None] {
        let native_render = native_services.render_architecture(
            &doc,
            &RenderArchitectureRequest {
                page_id: page_opt.map(str::to_string),
                ..Default::default()
            },
            &NeverCancelled,
        )?;
        let wasm_raw_1 = layout_yaml_json(SERVERLESS_YAML, page_opt);
        let wasm_raw_2 = layout_yaml_json(SERVERLESS_YAML, page_opt);
        assert_eq!(
            wasm_raw_1, wasm_raw_2,
            "WASM layout output must be byte-for-byte deterministic"
        );

        let wasm_val: serde_json::Value = serde_json::from_str(&wasm_raw_1)?;
        assert_eq!(wasm_val["ok"], true);
        assert_eq!(
            wasm_val["validation"],
            serde_json::to_value(&native_render.validation)?
        );
        assert_eq!(
            wasm_val["layouts"],
            serde_json::to_value(&native_render.layouts)?
        );

        let layout = &native_render.layouts[0];
        assert_eq!(layout.layout_version, 2);
        assert_eq!(layout.quality.hard.total_violations(), 0);
        assert_eq!(layout.quality.missing_visible_edge_labels, 0);
        assert_eq!(layout.quality.edge_label_body_overlaps, 0);
        assert_eq!(layout.quality.edge_label_header_overlaps, 0);
        assert_eq!(layout.quality.edge_label_label_overlaps, 0);
        assert!(!layout.quality.label_search_budget_exhausted);
        for (edge_id, route) in &layout.edges {
            assert!(
                !route.label_lines.is_empty() && route.label_rect.is_some(),
                "edge '{edge_id}' missing rendered label_lines or label_rect"
            );
        }
    }

    // 3. Export parity across SVG, Draw.io XML, and Mermaid.
    for (fmt_str, fmt_enum) in [
        ("svg", ExportFormat::Svg),
        ("drawio", ExportFormat::Drawio),
        ("mermaid", ExportFormat::Mermaid),
    ] {
        let native_export = native_services.export_architecture(
            &doc,
            &ExportArchitectureRequest {
                format: fmt_enum,
                page_id: Some("page_main".to_string()),
                ..Default::default()
            },
            &NeverCancelled,
        )?;
        let wasm_raw_1 = export_yaml_json(SERVERLESS_YAML, fmt_str, Some("page_main"));
        let wasm_raw_2 = export_yaml_json(SERVERLESS_YAML, fmt_str, Some("page_main"));
        assert_eq!(
            wasm_raw_1, wasm_raw_2,
            "WASM export '{fmt_str}' must be byte-for-byte deterministic"
        );

        let wasm_val: serde_json::Value = serde_json::from_str(&wasm_raw_1)?;
        assert_eq!(wasm_val["ok"], true);
        assert_eq!(
            wasm_val["format"],
            serde_json::to_value(&native_export.output.format)?
        );
        assert_eq!(
            wasm_val["fidelity"],
            serde_json::to_value(native_export.output.fidelity)?
        );
        assert_eq!(
            wasm_val["provenance"],
            serde_json::to_value(&native_export.output.provenance)?
        );
        assert_eq!(
            wasm_val["data"].as_str(),
            native_export.output.as_str().ok(),
            "exported '{fmt_str}' payload differs between WASM facade and native core"
        );

        let data = wasm_val["data"].as_str().unwrap_or_default();
        match fmt_enum {
            ExportFormat::Svg => {
                assert!(data.contains("<svg "));
                assert!(!data.contains("foreignObject"));
                assert!(
                    data.contains("WithDecryption=true"),
                    "SVG export should preserve Edge.description metadata"
                );
            }
            ExportFormat::Drawio => {
                assert!(data.contains("<mxfile"));
                assert!(
                    data.contains("p2a_description"),
                    "Draw.io export should preserve Edge.description attribute"
                );
            }
            ExportFormat::Mermaid => {
                assert!(data.contains("flowchart"));
                assert!(
                    !native_export.output.warnings.is_empty(),
                    "Mermaid export must disclose fidelity warning when Edge.description is omitted"
                );
            }
            ExportFormat::Png => {}
        }
    }

    Ok(())
}

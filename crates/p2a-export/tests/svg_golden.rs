//! Golden SVG & Mermaid export tests: validity, traceability, provenance,
//! determinism, theme presets, and the absolute prohibition on `<foreignObject>`.

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_export::{
    export_mermaid, export_svg, IconAssetProvider, MermaidExportOptions, SvgExportOptions,
    EXPORTER_VERSION,
};
use p2a_layout::{
    layout_page, ApproxTextMeasurer, LayoutOptions, EDGE_LABEL_FONT_SIZE, EDGE_LABEL_LINE_HEIGHT,
};
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::parse_yaml;
use p2a_schema::projection::ExportFidelity;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct MemoryAssets {
    files: BTreeMap<String, Vec<u8>>,
}

impl MemoryAssets {
    fn empty() -> Self {
        Self {
            files: BTreeMap::new(),
        }
    }

    fn with_svg(mut self, path: &str, body: &str) -> Self {
        self.files
            .insert(path.to_string(), body.as_bytes().to_vec());
        self
    }
}

impl IconAssetProvider for MemoryAssets {
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>> {
        self.files.get(relative_asset_path).cloned()
    }
}

const LAMBDA_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 80">
<defs><linearGradient id="grad1"><stop offset="0%" stop-color="#ED7100"/></linearGradient></defs>
<rect width="80" height="80" fill="url(#grad1)"/></svg>"##;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SHORTHAND: &str = include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");
const LOGICAL: &str = include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");

fn export_fixture_output(
    yaml: &str,
    assets: &dyn IconAssetProvider,
    options: &SvgExportOptions,
) -> Result<p2a_export::ExportOutput, Box<dyn std::error::Error>> {
    let doc = parse_yaml(yaml)?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    Ok(export_svg(&doc, &layout, &registry, assets, options)?)
}

#[test]
fn golden_fixtures_never_contain_foreign_object_and_include_provenance() -> TestResult {
    for (name, yaml) in [
        ("aws-workload-discovery", GOLDEN_AWS),
        ("shorthand-single-page", SHORTHAND),
        ("logical-architecture", LOGICAL),
    ] {
        let output =
            export_fixture_output(yaml, &MemoryAssets::empty(), &SvgExportOptions::default())?;
        let svg = output.as_str()?;
        assert!(
            !svg.to_ascii_lowercase().contains("<foreignobject"),
            "{name} exported SVG must never contain <foreignObject>"
        );
        assert!(svg.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert_eq!(output.provenance.exporter_version, EXPORTER_VERSION);
        assert!(!output.provenance.topology_fingerprint.is_empty());
        assert!(!output.provenance.full_fingerprint.is_empty());
        assert!(!output.provenance.options_hash.is_empty());
        assert!(output.provenance.catalog_content_hash.is_some());
    }
    Ok(())
}

#[test]
fn exported_svg_embeds_sanitized_symbol_and_trace_attributes() -> TestResult {
    let assets =
        MemoryAssets::empty().with_svg("icons/services/compute/aws-lambda.svg", LAMBDA_SVG);
    let output = export_fixture_output(SHORTHAND, &assets, &SvgExportOptions::default())?;
    let svg = output.as_str()?;

    assert_eq!(output.provenance.icons_embedded, 1);
    assert!(svg.contains("<symbol id=\"sym-"), "symbol must be embedded");
    assert!(
        svg.contains("<use href=\"#sym-"),
        "symbol must be referenced"
    );
    assert!(
        svg.contains("data-p2a-id=\"fn_orders\""),
        "node must carry trace attribute"
    );
    assert!(
        svg.contains("data-p2a-kind=\"node\""),
        "node kind attribute must be present"
    );
    assert!(
        svg.contains("data-p2a-entry-id=\"service:compute:aws-lambda\""),
        "catalog entry id must be traceable"
    );
    assert!(
        svg.contains("id=\"") && !svg.contains("id=\"grad1\""),
        "source icon ids must be namespaced"
    );
    assert!(
        svg.contains("url(#") && !svg.contains("url(#grad1)"),
        "url(#..) references must be rewritten to the namespaced id"
    );
    Ok(())
}

#[test]
fn golden_aws_exports_all_themes_smooth_step_and_mermaid_lossy_projection() -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    for preset in [
        ThemePreset::AwsOfficial,
        ThemePreset::MinimalBw,
        ThemePreset::Dark,
    ] {
        let out = export_svg(
            &doc,
            &layout,
            &registry,
            &MemoryAssets::empty(),
            &SvgExportOptions {
                theme: preset,
                edge_routing: EdgeRoutingStyle::SmoothStep,
                include_trace_attributes: true,
            },
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        assert!(svg.contains("data-p2a-id=\"aws_cloud\""));
        assert!(svg.contains("data-p2a-id=\"appsync\""));
        assert!(out.has_warning("EXPORT_ICON_FALLBACK_USED"));
    }

    let mermaid = export_mermaid(&doc, &layout, &MermaidExportOptions::default())?;
    let mmd = mermaid.as_str()?;
    assert_eq!(mermaid.fidelity, ExportFidelity::Lossy);
    assert!(mmd.contains("flowchart LR"));
    assert!(mmd.contains("subgraph aws_cloud"));
    assert!(mmd.contains("appsync"));
    Ok(())
}

#[test]
fn export_is_byte_deterministic_across_repeated_runs() -> TestResult {
    let first = export_fixture_output(
        GOLDEN_AWS,
        &MemoryAssets::empty(),
        &SvgExportOptions::default(),
    )?;
    let second = export_fixture_output(
        GOLDEN_AWS,
        &MemoryAssets::empty(),
        &SvgExportOptions::default(),
    )?;
    assert_eq!(
        first.bytes, second.bytes,
        "SVG export must be byte-deterministic"
    );
    Ok(())
}

#[test]
fn svg_edge_label_chip_matches_rust_outer_rect_and_typography_across_themes() -> TestResult {
    let mut doc = parse_yaml(LOGICAL)?;
    // Give e_cust_api a multi-line truncated label & description to test chip parity & <title>/<desc>.
    if let Some(e) = doc.pages[0]
        .topology
        .edges
        .iter_mut()
        .find(|e| e.id == "e_cust_api")
    {
        e.label = Some(
            "Invoke Bedrock Converse API with strict JSON schema validation & retry".to_string(),
        );
        e.description = Some("Full protocol & IAM details <preserved>".to_string());
    }

    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let route = &layout.edges["e_cust_api"];
    let lr = route
        .label_rect
        .ok_or("expected label_rect on e_cust_api")?;
    assert!(route.label_truncated);
    assert_eq!(route.label_lines.len(), 2);

    for preset in [
        ThemePreset::AwsOfficial,
        ThemePreset::MinimalBw,
        ThemePreset::Dark,
    ] {
        let out = export_svg(
            &doc,
            &layout,
            &registry,
            &MemoryAssets::empty(),
            &SvgExportOptions {
                theme: preset,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                include_trace_attributes: true,
            },
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        // Exact Rust outer chip rect (no -2/+4 ad-hoc padding).
        let expected_rect = format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"",
            lr.x, lr.y, lr.w, lr.h
        );
        assert!(
            svg.contains(&expected_rect),
            "SVG missing exact chip rect `{expected_rect}` for theme {preset:?}"
        );
        assert!(
            svg.contains(&format!("font-size=\"{EDGE_LABEL_FONT_SIZE}\"")),
            "SVG missing shared EDGE_LABEL_FONT_SIZE={EDGE_LABEL_FONT_SIZE}"
        );
        assert!(
            svg.contains(&format!("dy=\"{EDGE_LABEL_LINE_HEIGHT}\"")),
            "SVG missing shared EDGE_LABEL_LINE_HEIGHT={EDGE_LABEL_LINE_HEIGHT}"
        );
        for line in &route.label_lines {
            let escaped = line.replace('&', "&amp;");
            assert!(
                svg.contains(&escaped),
                "SVG missing Rust-wrapped edge line `{escaped}`"
            );
        }
        assert!(svg.contains("<title>Invoke Bedrock Converse API with strict JSON schema validation &amp; retry</title>"));
        assert!(svg.contains("<desc>Full protocol &amp; IAM details &lt;preserved&gt;</desc>"));
    }
    Ok(())
}

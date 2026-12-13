//! P1-1 regression tests: container header subtitles must be separated from the
//! title by an explicit `dx` presentation attribute instead of a leading space
//! inside `<tspan>` (leading whitespace is collapsed by `usvg`/`resvg` and some
//! SVG viewers, producing `AWS Account(Global + Regional)`).

use p2a_catalog::CatalogRegistry;
use p2a_export::{export_svg, NoIconAssets, SvgExportOptions};
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SUBTITLE_DOC: &str = r#"
schema_version: 1
meta: { id: "p1_1_subtitle_spacing", title: "P1-1 Subtitle Spacing" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      containers:
        - { id: "c_acct", kind: "aws_account", label: "AWS Account", subtitle: "Global + Regional" }
        - { id: "c_reg", kind: "region", label: "Primary Region", subtitle: "us-east-1", parent: "c_acct" }
        - { id: "c_ext", kind: "component_group", label: "External Zone", subtitle: "GitHub & Human Review" }
        - { id: "c_plain", kind: "component_group", label: "No Subtitle Group", subtitle: "   " }
      nodes:
        - id: "fn_handler"
          label: "Orchestrator"
          parent: "c_reg"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            slug: "aws-lambda"
            asset: "icons/services/compute/aws-lambda.svg"
        - id: "github_repo"
          kind: "external_system"
          label: "GitHub Repository"
          parent: "c_ext"
        - id: "plain_actor"
          kind: "actor"
          label: "Operator"
          parent: "c_plain"
      edges:
        - { id: "e_1", from: "fn_handler", to: "github_repo", label: "Open PR" }
"#;

fn render_subtitle_svg() -> Result<String, Box<dyn std::error::Error>> {
    let doc = parse_yaml(SUBTITLE_DOC)?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let out = export_svg(
        &doc,
        &layout,
        &registry,
        &NoIconAssets,
        &SvgExportOptions::default(),
    )?;
    Ok(out.as_str()?.to_string())
}

fn subtitle_tspans(svg: &str) -> Vec<&str> {
    svg.match_indices("<tspan dx=\"4\"")
        .filter_map(|(start, _)| {
            let rest = &svg[start..];
            rest.find("</tspan>")
                .map(|end| &rest[..end + "</tspan>".len()])
        })
        .collect()
}

#[test]
fn container_subtitle_uses_dx_offset_without_leading_whitespace() -> TestResult {
    let svg = render_subtitle_svg()?;

    let tspans = subtitle_tspans(&svg);
    assert_eq!(
        tspans.len(),
        3,
        "expected exactly one dx subtitle tspan per non-empty subtitle, got {tspans:?}"
    );
    for tspan in &tspans {
        assert!(
            tspan.starts_with("<tspan dx=\"4\" font-size=\"10\" font-weight=\"400\" fill=\""),
            "unexpected subtitle tspan attributes: {tspan}"
        );
        assert!(
            tspan.contains("\">("),
            "subtitle content must start with '(' directly: {tspan}"
        );
    }
    assert!(svg.contains(">(Global + Regional)</tspan>"));
    assert!(svg.contains(">(us-east-1)</tspan>"));

    // No leading whitespace inside any tspan (the collapsed-space bug pattern).
    assert!(
        !svg.contains("\"> ("),
        "SVG must not emit a leading space inside <tspan>"
    );
    for (start, _) in svg.match_indices("<tspan") {
        let rest = &svg[start..];
        let Some(gt) = rest.find('>') else {
            return Err("unterminated <tspan> start tag".into());
        };
        let content = &rest[gt + 1..];
        assert!(
            !content.starts_with(' '),
            "tspan content must not start with whitespace: {}",
            &rest[..rest.len().min(120)]
        );
    }

    // Empty / whitespace-only subtitles do not emit a tspan at all.
    assert!(svg.contains(">No Subtitle Group</text>"));
    Ok(())
}

#[test]
fn container_subtitle_dx_is_presentation_only_and_preserves_escaped_text() -> TestResult {
    let svg = render_subtitle_svg()?;

    // `dx` must not alter the text content: escaped entities stay intact and
    // inner spaces are never encoded (keeps SVG <-> Canvas text in sync).
    assert!(svg.contains(">(GitHub &amp; Human Review)</tspan>"));
    assert!(!svg.contains("GitHub & Human"));
    assert!(!svg.contains("&#32;"));
    assert!(!svg.contains("&#x20;"));
    assert!(!svg.contains("&nbsp;"));
    assert!(!svg.contains("Global&#"));

    // Titles stay immediately followed by the subtitle tspan, no stray spacing.
    assert!(svg.contains(">AWS Account<tspan dx=\"4\" "));
    assert!(svg.contains(">Primary Region<tspan dx=\"4\" "));
    assert!(svg.contains(">External Zone<tspan dx=\"4\" "));
    Ok(())
}

#[test]
fn container_subtitle_svg_never_contains_foreign_object() -> TestResult {
    let svg = render_subtitle_svg()?;
    assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
    Ok(())
}

#[cfg(feature = "png")]
#[test]
fn container_subtitle_svg_rasterizes_to_valid_png() -> TestResult {
    use p2a_export::{export_png, PngExportOptions};

    let svg = render_subtitle_svg()?;
    let png = export_png(&svg, &PngExportOptions::default())?;
    assert!(png.len() > 24);
    assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");
    let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    assert!(w > 100 && h > 100, "unexpected PNG dimensions {w}x{h}");
    Ok(())
}

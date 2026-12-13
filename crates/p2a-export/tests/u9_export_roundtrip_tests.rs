use p2a_catalog::CatalogRegistry;
use p2a_export::{
    export_drawio, export_svg, import_drawio, DrawioExportOptions, DrawioImportOptions,
    NoIconAssets, SvgExportOptions,
};
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::{parse_yaml, validate_document, AnnotationKind};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn extract_group(svg: &str, kind: &str, id: &str) -> Result<String, Box<dyn std::error::Error>> {
    let needle = format!("data-p2a-id=\"{id}\" data-p2a-kind=\"{kind}\"");
    let idx = svg
        .find(&needle)
        .ok_or_else(|| format!("missing SVG group for {kind} '{id}'"))?;
    let g_start = svg[..idx]
        .rfind("<g")
        .ok_or_else(|| format!("missing <g open for {id}"))?;
    let g_end = svg[idx..]
        .find("</g>")
        .ok_or_else(|| format!("missing </g> close for {id}"))?;
    Ok(svg[g_start..idx + g_end + 4].to_string())
}

fn extract_edge_path_d(svg: &str, edge_id: &str) -> Result<String, Box<dyn std::error::Error>> {
    let g = extract_group(svg, "edge", edge_id)?;
    let d_start = g
        .find("<path d=\"")
        .ok_or_else(|| format!("missing <path d= for edge '{edge_id}'"))?
        + "<path d=\"".len();
    let d_end = g[d_start..]
        .find('"')
        .ok_or_else(|| format!("unterminated path d= for edge '{edge_id}'"))?;
    Ok(g[d_start..d_start + d_end].to_string())
}

#[test]
fn svg_export_supports_all_four_per_edge_routing_styles_and_preserves_none_default() -> TestResult {
    let base_yaml = r#"
schema_version: 1
meta: { id: "u9_svg_routing", title: "U9 SVG Routing" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "a", label: "Alpha" }
        - { id: "b", label: "Beta" }
        - { id: "c", label: "Gamma" }
      edges:
        - { id: "e_ab", from: "a", to: "b" }
        - { id: "e_ac", from: "a", to: "c" }
    layout_overrides:
      nodes:
        a: { x: 40, y: 80, pinned: true }
        b: { x: 240, y: 180, pinned: true }
        c: { x: 240, y: 300, pinned: true }
"#;
    let registry = CatalogRegistry::from_embedded()?;
    let base_doc = parse_yaml(base_yaml)?;
    let base_layout = layout_page(
        &base_doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let default_svg = export_svg(
        &base_doc,
        &base_layout,
        &registry,
        &NoIconAssets,
        &SvgExportOptions::default(),
    )?;
    assert!(!default_svg
        .as_str()?
        .to_ascii_lowercase()
        .contains("<foreignobject"));

    let mut path_by_style = Vec::new();
    for style in [
        EdgeRoutingStyle::Orthogonal,
        EdgeRoutingStyle::SmoothStep,
        EdgeRoutingStyle::Bezier,
        EdgeRoutingStyle::Straight,
    ] {
        let mut doc = base_doc.clone();
        doc.pages[0]
            .layout_overrides
            .edges
            .entry("e_ab".to_string())
            .or_default()
            .routing_style = Some(style);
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
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        let d = extract_edge_path_d(svg, "e_ab")?;
        if style == EdgeRoutingStyle::Orthogonal {
            assert_eq!(d, extract_edge_path_d(default_svg.as_str()?, "e_ab")?);
        }
        if style == EdgeRoutingStyle::Bezier {
            assert!(d.contains(" C "), "expected cubic Bezier C in '{d}'");
        }
        if style == EdgeRoutingStyle::SmoothStep {
            assert!(d.contains(" Q "), "expected rounded Q in '{d}'");
        }
        if style == EdgeRoutingStyle::Straight {
            assert!(!d.contains(" Q ") && !d.contains(" C "));
        }
        path_by_style.push(d);
    }

    // All 4 routing styles produce distinct path strings.
    let unique: std::collections::BTreeSet<&str> =
        path_by_style.iter().map(String::as_str).collect();
    assert_eq!(unique.len(), 4, "got paths: {path_by_style:?}");
    Ok(())
}

#[test]
fn svg_straight_routing_falls_back_around_blocking_node_instead_of_piercing_it() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u9_svg_obstacle", title: "U9 SVG Obstacle" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "a", label: "Source" }
        - { id: "blocker", label: "Blocker" }
        - { id: "c", label: "Target" }
      edges:
        - { id: "e_ac", from: "a", to: "c" }
    layout_overrides:
      nodes:
        a: { x: 40, y: 120, pinned: true }
        blocker: { x: 200, y: 120, pinned: true }
        c: { x: 360, y: 120, pinned: true }
      edges:
        e_ac:
          source_port: { side: right, offset: 0.5 }
          target_port: { side: left, offset: 0.5 }
          routing_style: straight
"#,
    )?;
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
    let d = extract_edge_path_d(out.as_str()?, "e_ac")?;
    // Direct line from a(104,152) to c(360,152) passes through blocker(200..264,120..184),
    // so SVG exporter must route around blocker using multiple segments / curves!
    assert!(
        d.matches(" L ").count() >= 2 || d.contains(" Q "),
        "expected obstacle-avoiding fallback path, got '{d}'"
    );
    Ok(())
}

#[test]
fn svg_export_renders_distinct_note_callout_legend_across_all_themes() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u9_svg_annotations", title: "U9 SVG Annotations" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      containers:
        - { id: "vpc", kind: "vpc", label: "Core VPC" }
      nodes:
        - { id: "api", label: "API Gateway", parent: "vpc" }
      annotations:
        - { id: "note_1", kind: "note", text: "Sticky note", attach_to: "api", parent: "vpc" }
        - { id: "callout_1", kind: "callout", text: "Critical callout", attach_to: "api", parent: "vpc" }
        - { id: "legend_1", kind: "legend", text: "Blue = Edge\nGreen = Lambda" }
"#,
    )?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        "page_main",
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
            &NoIconAssets,
            &SvgExportOptions {
                theme: preset,
                ..SvgExportOptions::default()
            },
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));

        let note_g = extract_group(svg, "annotation", "note_1")?;
        assert!(note_g.contains("data-p2a-annotation-kind=\"note\""));
        assert!(note_g.contains("<path "));

        let callout_g = extract_group(svg, "annotation", "callout_1")?;
        assert!(callout_g.contains("data-p2a-annotation-kind=\"callout\""));
        assert!(callout_g.contains(">CALLOUT</text>"));
        assert!(callout_g.contains("width=\"4\""));

        let legend_g = extract_group(svg, "annotation", "legend_1")?;
        assert!(legend_g.contains("data-p2a-annotation-kind=\"legend\""));
        assert!(legend_g.contains(">LEGEND</text>"));
        assert!(legend_g.contains("text-anchor=\"start\""));
        assert!(legend_g.contains("Blue = Edge"));
        assert!(legend_g.contains("Green = Lambda"));
    }
    Ok(())
}

#[test]
fn drawio_roundtrip_preserves_edge_routing_styles_and_annotations() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u9_drawio_rt", title: "U9 Drawio Roundtrip" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      containers:
        - { id: "vpc", kind: "vpc", label: "Main VPC" }
      nodes:
        - { id: "api", label: "API", parent: "vpc" }
        - { id: "worker", label: "Worker", parent: "vpc" }
      edges:
        - { id: "e_curved", from: "api", to: "worker", label: "async" }
        - { id: "e_straight", from: "worker", to: "api", label: "ack" }
      annotations:
        - { id: "note_1", kind: "note", text: "Note body", attach_to: "api", parent: "vpc" }
        - { id: "callout_1", kind: "callout", text: "Callout body", attach_to: "worker", parent: "vpc" }
        - { id: "legend_1", kind: "legend", text: "Line 1\nLine 2" }
    layout_overrides:
      edges:
        e_curved:
          routing_style: bezier
        e_straight:
          routing_style: straight
"#,
    )?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let exported = export_drawio(&doc, &layout, &registry, &DrawioExportOptions::default())?;
    let xml = exported.as_str()?;
    assert!(xml.contains("curved=1;"));
    assert!(xml.contains("p2a_routing_style=bezier;"));
    assert!(xml.contains("edgeStyle=none;"));
    assert!(xml.contains("p2a_routing_style=straight;"));
    assert!(xml.contains("p2a_annotation_kind=note;"));
    assert!(xml.contains("p2a_annotation_kind=callout;"));
    assert!(xml.contains("p2a_annotation_kind=legend;"));
    assert!(xml.contains("p2a_attach_to=api;"));
    assert!(xml.contains("Line 1&#10;Line 2"));

    let imported = import_drawio(&exported.bytes, &DrawioImportOptions::default())?;
    let report = validate_document(&imported.document);
    assert!(
        !report.has_errors(),
        "imported document validation errors: {:?}",
        report.issues
    );

    let page = &imported.document.pages[0];
    assert_eq!(
        page.layout_overrides.edges["e_curved"].routing_style,
        Some(EdgeRoutingStyle::Bezier)
    );
    assert_eq!(
        page.layout_overrides.edges["e_straight"].routing_style,
        Some(EdgeRoutingStyle::Straight)
    );
    assert_eq!(imported.summary.annotations_mapped, 3);
    assert_eq!(page.topology.annotations.len(), 3);

    let note = page
        .topology
        .annotations
        .iter()
        .find(|a| a.id == "note_1")
        .ok_or("missing note_1")?;
    assert_eq!(note.kind, AnnotationKind::Note);
    assert_eq!(note.attach_to.as_deref(), Some("api"));
    assert_eq!(note.parent.as_deref(), Some("vpc"));

    let legend = page
        .topology
        .annotations
        .iter()
        .find(|a| a.id == "legend_1")
        .ok_or("missing legend_1")?;
    assert_eq!(legend.kind, AnnotationKind::Legend);
    assert_eq!(legend.text, "Line 1\nLine 2");
    assert!(page.layout_overrides.annotations["legend_1"].pinned);
    Ok(())
}

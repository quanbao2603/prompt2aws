//! DQA-1b export fidelity and Draw.io `<object>` round-trip tests for `Edge.description`.

use std::collections::BTreeMap;
use std::io::Write as _;

use base64::Engine as _;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use p2a_catalog::CatalogRegistry;
use p2a_export::{
    export_drawio, export_drawio_multipage, export_mermaid, export_svg, finalize_png_export_output,
    import_drawio, DrawioExportOptions, DrawioImportOptions, MermaidExportOptions, NoIconAssets,
    SvgExportOptions, EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED,
};
use p2a_layout::{layout_document, layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::projection::{DrawioCompression, ExportFidelity, PageProjections};
use p2a_schema::{
    validate_document, ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef,
    DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn make_lambda_node(id: &str, label: &str) -> Node {
    Node {
        id: id.to_string(),
        kind: NodeKind::Service,
        label: label.to_string(),
        subtitle: None,
        parent: None,
        catalog_ref: Some(CatalogRef {
            catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
            entry_id: "service:compute:aws-lambda".to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("compute".to_string()),
            slug: "aws-lambda".to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }
}

fn make_edge(id: &str, from: &str, to: &str, label: Option<&str>, desc: Option<&str>) -> Edge {
    Edge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        label: label.map(str::to_string),
        description: desc.map(str::to_string),
        direction: EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
    }
}

fn build_doc_with_edges(edges: Vec<Edge>) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 1,
        meta: DocumentMeta {
            id: "doc_edge_desc".to_string(),
            title: "Edge Description Test".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Main".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers: Vec::new(),
                nodes: vec![
                    make_lambda_node("fn_a", "Lambda A"),
                    make_lambda_node("fn_b", "Lambda B"),
                    make_lambda_node("fn_c", "Lambda C"),
                ],
                edges,
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        }],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

#[test]
fn svg_emits_escaped_title_and_desc_inside_edge_group_without_foreign_object() -> TestResult {
    let hostile_label = "Invoke <script>alert('xss')</script> & \"quotes\"";
    let hostile_desc =
        "Calls <foreignObject><body>bad</body></foreignObject> & checks 'A' < 'B' > 'C'";
    let doc = build_doc_with_edges(vec![
        make_edge(
            "e_both",
            "fn_a",
            "fn_b",
            Some(hostile_label),
            Some(hostile_desc),
        ),
        make_edge(
            "e_desc_only",
            "fn_b",
            "fn_c",
            None,
            Some("Only description"),
        ),
        make_edge("e_plain", "fn_a", "fn_c", None, None),
    ]);
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let svg_out = export_svg(
        &doc,
        &layout,
        &registry,
        &NoIconAssets,
        &SvgExportOptions::default(),
    )?;
    let svg = svg_out.as_str()?;
    let lower = svg.to_ascii_lowercase();

    assert!(!lower.contains("<foreignobject"));
    assert!(!lower.contains("<script"));
    assert!(!lower.contains("javascript:"));
    assert!(!lower.contains("href=\"http"));
    assert!(!lower.contains("href='http"));
    assert!(lower.contains("xmlns=\"http://www.w3.org/2000/svg\""));

    assert!(svg.contains(
        "<title>Invoke &lt;script&gt;alert(&apos;xss&apos;)&lt;/script&gt; &amp; &quot;quotes&quot;</title>"
    ));
    assert!(svg.contains(
        "<desc>Calls &lt;foreignObject&gt;&lt;body&gt;bad&lt;/body&gt;&lt;/foreignObject&gt; &amp; checks &apos;A&apos; &lt; &apos;B&apos; &gt; &apos;C&apos;</desc>"
    ));
    assert!(svg.contains("<desc>Only description</desc>"));

    // Unlabeled edge without description must not emit empty <title> or <desc>.
    let plain_idx = svg
        .find("data-p2a-id=\"e_plain\"")
        .ok_or("missing e_plain group")?;
    let plain_end = svg[plain_idx..]
        .find("</g>")
        .ok_or("missing closing </g> for e_plain")?;
    let plain_group = &svg[plain_idx..plain_idx + plain_end];
    assert!(!plain_group.contains("<title>"));
    assert!(!plain_group.contains("<desc>"));
    Ok(())
}

#[test]
fn drawio_roundtrips_object_p2a_description_uncompressed_and_compressed() -> TestResult {
    let rich_desc =
        "Line 1: <script>alert(1)</script> & \"TLS 1.3\"\nLine 2: WithDecryption=true — 日本語";
    let doc = build_doc_with_edges(vec![
        make_edge("e_rich", "fn_a", "fn_b", Some("GetParam"), Some(rich_desc)),
        make_edge("e_desc_only", "fn_b", "fn_c", None, Some("Async retry")),
        make_edge("e_plain", "fn_a", "fn_c", Some("Plain"), None),
    ]);
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let exported = export_drawio(&doc, &layout, &registry, &DrawioExportOptions::default())?;
    assert_eq!(exported.fidelity, ExportFidelity::Lossless);
    let xml = exported.as_str()?;
    assert!(xml.contains("<object "));
    assert!(xml.contains("p2a_description=\""));
    assert!(!xml.to_ascii_lowercase().contains("<script"));
    assert!(!xml.contains("html=1"));

    // 1. Uncompressed plain_xml round-trip
    let imported = import_drawio(&exported.bytes, &DrawioImportOptions::default())?;
    assert_eq!(imported.fidelity, ExportFidelity::Lossless);
    let report = validate_document(&imported.document);
    assert!(
        !report.has_errors(),
        "validation errors: {:?}",
        report.issues
    );

    let edges = &imported.document.pages[0].topology.edges;
    let rich = edges
        .iter()
        .find(|e| e.id == "e_rich")
        .ok_or("missing e_rich")?;
    assert_eq!(rich.label.as_deref(), Some("GetParam"));
    assert_eq!(rich.description.as_deref(), Some(rich_desc));

    let desc_only = edges
        .iter()
        .find(|e| e.id == "e_desc_only")
        .ok_or("missing e_desc_only")?;
    assert_eq!(desc_only.label, None);
    assert_eq!(desc_only.description.as_deref(), Some("Async retry"));

    let plain = edges
        .iter()
        .find(|e| e.id == "e_plain")
        .ok_or("missing e_plain")?;
    assert_eq!(plain.label.as_deref(), Some("Plain"));
    assert_eq!(plain.description, None);

    // 2. Compressed (deflate_base64, including URL-encoded variant) round-trip
    let gm_start = xml.find("<mxGraphModel").ok_or("missing mxGraphModel")?;
    let gm_end = xml
        .rfind("</mxGraphModel>")
        .ok_or("missing </mxGraphModel>")?
        + "</mxGraphModel>".len();
    let graph_xml = &xml[gm_start..gm_end];
    let url_encoded = graph_xml
        .replace('%', "%25")
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace('"', "%22")
        .replace(' ', "%20");
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(url_encoded.as_bytes())?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(enc.finish()?);
    let compressed_mxfile = format!(
        "<mxfile version=\"24.0\"><diagram id=\"d1\" name=\"Main\">{b64}</diagram></mxfile>"
    );

    let imported_cmp = import_drawio(
        compressed_mxfile.as_bytes(),
        &DrawioImportOptions::default(),
    )?;
    let proj = imported_cmp.document.pages[0]
        .projections
        .drawio
        .as_ref()
        .ok_or("missing drawio projection")?;
    assert_eq!(proj.compression, DrawioCompression::DeflateBase64);
    let rich_cmp = imported_cmp.document.pages[0]
        .topology
        .edges
        .iter()
        .find(|e| e.id == "e_rich")
        .ok_or("missing e_rich in compressed import")?;
    assert_eq!(rich_cmp.description.as_deref(), Some(rich_desc));
    assert_eq!(rich_cmp.label.as_deref(), Some("GetParam"));
    Ok(())
}

#[test]
fn drawio_multipage_exports_and_roundtrips_p2a_description_per_page() -> TestResult {
    let mut doc = build_doc_with_edges(vec![make_edge(
        "e_p1",
        "fn_a",
        "fn_b",
        Some("Call 1"),
        Some("Page 1 edge description <tag>"),
    )]);
    let mut page2 = doc.pages[0].clone();
    page2.id = "page_two".to_string();
    page2.name = "Second".to_string();
    page2.topology.edges = vec![make_edge(
        "e_p2",
        "fn_b",
        "fn_c",
        Some("Call 2"),
        Some("Page 2 edge description & details"),
    )];
    doc.pages.push(page2);

    let registry = CatalogRegistry::from_embedded()?;
    let layouts = layout_document(
        &doc,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let out = export_drawio_multipage(&doc, &layouts, &registry, &DrawioExportOptions::default())?;
    let xml = out.as_str()?;
    assert!(!xml.to_ascii_lowercase().contains("<script"));
    assert_eq!(xml.matches("<object ").count(), 2);
    assert!(xml.contains("Page 1 edge description &lt;tag&gt;"));
    assert!(xml.contains("Page 2 edge description &amp; details"));

    // Split each <diagram>...</diagram> into a standalone mxfile and verify round-trip.
    let mut search_from = 0usize;
    let mut recovered = Vec::new();
    while let Some(rel) = xml[search_from..].find("<diagram ") {
        let start = search_from + rel;
        let end_rel = xml[start..]
            .find("</diagram>")
            .ok_or("missing </diagram>")?;
        let end = start + end_rel + "</diagram>".len();
        let single_mxfile = format!("<mxfile>{}</mxfile>", &xml[start..end]);
        let imported = import_drawio(single_mxfile.as_bytes(), &DrawioImportOptions::default())?;
        recovered.push(
            imported.document.pages[0].topology.edges[0]
                .description
                .clone(),
        );
        search_from = end;
    }
    assert_eq!(
        recovered,
        vec![
            Some("Page 1 edge description <tag>".to_string()),
            Some("Page 2 edge description & details".to_string()),
        ]
    );
    Ok(())
}

#[test]
fn drawio_import_handles_self_closing_and_opaque_object_wrappers() -> TestResult {
    let mxfile = r#"<mxfile><diagram id="d1" name="EdgeCases"><mxGraphModel><root>
        <mxCell id="0"/>
        <mxCell id="1" parent="0"/>
        <object id="ignored" label="Empty" p2a_description="No inner cell"/>
        <mxCell id="n1" value="Lambda" style="rounded=1;" vertex="1" parent="1">
            <mxGeometry x="0" y="0" width="64" height="64" as="geometry"/>
        </mxCell>
        <object id="c-e_dangling" label="Dangling" p2a_description="Preserved opaque">
            <mxCell style="edgeStyle=orthogonalEdgeStyle;" edge="1" parent="1" source="n1" target="missing_target">
                <mxGeometry relative="1" as="geometry"/>
            </mxCell>
        </object>
    </root></mxGraphModel></diagram></mxfile>"#;

    let imported = import_drawio(mxfile.as_bytes(), &DrawioImportOptions::default())?;
    assert_eq!(imported.summary.nodes_mapped, 1);
    assert_eq!(imported.summary.opaque_cells_preserved, 1);
    let opaque = &imported.document.pages[0]
        .projections
        .drawio
        .as_ref()
        .ok_or("missing drawio projection")?
        .opaque_cells[0];
    assert!(opaque
        .raw_xml
        .contains("p2a_description=\"Preserved opaque\""));
    Ok(())
}

#[test]
fn mermaid_and_png_report_explicit_warning_when_edge_description_omitted() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let doc_with_desc = build_doc_with_edges(vec![make_edge(
        "e_bedrock",
        "fn_a",
        "fn_b",
        Some("Converse"),
        Some("Calls Bedrock Converse API with strict JSON schema"),
    )]);
    let layout_with_desc = layout_page(
        &doc_with_desc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let mmd = export_mermaid(
        &doc_with_desc,
        &layout_with_desc,
        &MermaidExportOptions::default(),
    )?;
    assert_eq!(mmd.fidelity, ExportFidelity::Lossy);
    assert!(mmd.has_warning(EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED));
    assert!(mmd.warnings.iter().any(|w| {
        w.code == EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED
            && w.element_id.as_deref() == Some("e_bedrock")
    }));

    // Verify finalize_png_export_output downgrades Lossless SVG to Lossy and emits warning.
    let svg_out = export_svg(
        &doc_with_desc,
        &layout_with_desc,
        &registry,
        &NoIconAssets,
        &SvgExportOptions::default(),
    )?;
    assert_eq!(svg_out.fidelity, ExportFidelity::Lossless);
    let png_out = finalize_png_export_output(svg_out, vec![1, 2, 3], &doc_with_desc, "page_main");
    assert_eq!(png_out.fidelity, ExportFidelity::Lossy);
    assert!(png_out.has_warning(EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED));

    // Without edge descriptions (or whitespace-only), neither Mermaid nor PNG emits the warning.
    let doc_no_desc = build_doc_with_edges(vec![make_edge(
        "e_plain",
        "fn_a",
        "fn_b",
        Some("Invoke"),
        Some("   "),
    )]);
    let layout_no_desc = layout_page(
        &doc_no_desc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let mmd_plain = export_mermaid(
        &doc_no_desc,
        &layout_no_desc,
        &MermaidExportOptions::default(),
    )?;
    assert!(!mmd_plain.has_warning(EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED));

    let svg_plain = export_svg(
        &doc_no_desc,
        &layout_no_desc,
        &registry,
        &NoIconAssets,
        &SvgExportOptions::default(),
    )?;
    let png_plain = finalize_png_export_output(svg_plain, vec![1, 2, 3], &doc_no_desc, "page_main");
    assert_eq!(png_plain.fidelity, ExportFidelity::Lossless);
    assert!(!png_plain.has_warning(EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED));
    Ok(())
}

#[cfg(feature = "png")]
#[test]
fn png_export_output_marks_lossy_and_warns_when_edge_has_description() -> TestResult {
    use p2a_export::{export_png_output, PngExportOptions};

    let registry = CatalogRegistry::from_embedded()?;
    let doc = build_doc_with_edges(vec![make_edge(
        "e_ssm",
        "fn_a",
        "fn_b",
        Some("GetParameter"),
        Some("WithDecryption=true for SecureString"),
    )]);
    let layout = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let out = export_png_output(
        &doc,
        &layout,
        &registry,
        &NoIconAssets,
        &SvgExportOptions {
            include_trace_attributes: false,
            ..SvgExportOptions::default()
        },
        &PngExportOptions::default(),
    )?;
    assert_eq!(out.format, "png");
    assert_eq!(out.mime_type, "image/png");
    assert!(out.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(out.fidelity, ExportFidelity::Lossy);
    assert!(out.has_warning(EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED));
    Ok(())
}

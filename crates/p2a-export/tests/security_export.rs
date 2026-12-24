//! Security boundary tests for `p2a-export`: XSS neutralization in labels & SVG icons,
//! XXE DOCTYPE/ENTITY rejection, deflate bomb ceiling, and stale layout mismatch guards.

use std::collections::BTreeMap;
use std::io::Write as _;

use base64::Engine as _;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use p2a_catalog::CatalogRegistry;
use p2a_export::{
    export_drawio, export_mermaid, export_svg, import_drawio, DrawioExportOptions,
    DrawioImportOptions, ExportError, IconAssetProvider, MermaidExportOptions, NoIconAssets,
    SvgExportOptions,
};
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct SingleAsset(BTreeMap<String, Vec<u8>>);

impl IconAssetProvider for SingleAsset {
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>> {
        self.0.get(relative_asset_path).cloned()
    }
}

#[test]
fn neutralizes_xss_in_labels_and_rejects_malicious_svg_icons() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "xss_test", title: "XSS" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - id: "fn_xss"
          label: "<script>alert('xss')</script>\" onload=\"evil()"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            slug: "aws-lambda"
            asset: "icons/services/compute/aws-lambda.svg"
      edges: []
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

    let malicious_icons = [
        r#"<svg viewBox="0 0 64 64"><script>alert(1)</script></svg>"#,
        r#"<svg viewBox="0 0 64 64"><rect onmouseover = "alert(1)" width="64" height="64"/></svg>"#,
        r#"<svg viewBox="0 0 64 64"><a href="javascript:alert(1)"><rect width="64" height="64"/></a></svg>"#,
        r#"<svg viewBox="0 0 64 64"><foreignObject width="64" height="64"><body/></foreignObject></svg>"#,
        r#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><svg viewBox="0 0 64 64">&xxe;</svg>"#,
        r#"<svg viewBox="0 0 64 64"><image xlink:href="http://evil.example/a.png"/></svg>"#,
    ];

    for evil_svg in malicious_icons {
        let mut map = BTreeMap::new();
        map.insert(
            "icons/services/compute/aws-lambda.svg".to_string(),
            evil_svg.as_bytes().to_vec(),
        );
        let out = export_svg(
            &doc,
            &layout,
            &registry,
            &SingleAsset(map),
            &SvgExportOptions::default(),
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<script"));
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        assert!(!svg.to_ascii_lowercase().contains("javascript:"));
        assert!(out.has_warning("EXPORT_ICON_ASSET_UNSAFE"));
        assert_eq!(out.provenance.icons_embedded, 0);
        assert_eq!(out.provenance.icons_fallback, 1);
    }
    Ok(())
}

#[test]
fn drawio_importer_blocks_xxe_doctype_and_deflate_bombs() -> TestResult {
    let xxe_xml = br#"<?xml version="1.0"?>
<!DOCTYPE mxfile [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>
<mxfile><diagram id="d1" name="x"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/></root></mxGraphModel></diagram></mxfile>"#;

    let Err(err) = import_drawio(xxe_xml, &DrawioImportOptions::default()) else {
        return Err("XXE DOCTYPE must be rejected".into());
    };
    assert!(matches!(err, ExportError::XmlDoctypeForbidden));
    assert_eq!(err.error_code(), "EXPORT_XML_DOCTYPE_FORBIDDEN");

    // Compress 36 MiB of zeroes (exceeds 32 MiB ceiling) -> tiny ~36 KiB payload!
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
    let zero_chunk = vec![b'A'; 1024 * 1024];
    for _ in 0..36 {
        enc.write_all(&zero_chunk)?;
    }
    let compressed = enc.finish()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(compressed);
    let bomb_xml = format!("<mxfile><diagram id=\"d1\" name=\"bomb\">{b64}</diagram></mxfile>");

    let Err(err) = import_drawio(bomb_xml.as_bytes(), &DrawioImportOptions::default()) else {
        return Err("deflate bomb must be rejected".into());
    };
    assert!(matches!(err, ExportError::DeflateBomb { .. }));
    assert_eq!(err.error_code(), "EXPORT_DEFLATE_BOMB");
    Ok(())
}

#[test]
fn rejects_stale_layout_result_from_different_topology() -> TestResult {
    let doc_a = parse_yaml(
        r#"
schema_version: 1
meta: { id: "doc_a", title: "A" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes: [{ id: "n1", label: "One" }]
"#,
    )?;
    let doc_b = parse_yaml(
        r#"
schema_version: 1
meta: { id: "doc_b", title: "B" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes: [{ id: "n1", label: "One" }, { id: "n2", label: "Two" }]
"#,
    )?;

    let registry = CatalogRegistry::from_embedded()?;
    let layout_a = layout_page(
        &doc_a,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let Err(e_svg) = export_svg(
        &doc_b,
        &layout_a,
        &registry,
        &NoIconAssets,
        &SvgExportOptions::default(),
    ) else {
        return Err("expected SVG LayoutMismatch".into());
    };
    assert_eq!(e_svg.error_code(), "EXPORT_LAYOUT_MISMATCH");

    let Err(e_drawio) = export_drawio(
        &doc_b,
        &layout_a,
        &registry,
        &DrawioExportOptions::default(),
    ) else {
        return Err("expected Drawio LayoutMismatch".into());
    };
    assert_eq!(e_drawio.error_code(), "EXPORT_LAYOUT_MISMATCH");

    let Err(e_mmd) = export_mermaid(&doc_b, &layout_a, &MermaidExportOptions::default()) else {
        return Err("expected Mermaid LayoutMismatch".into());
    };
    assert_eq!(e_mmd.error_code(), "EXPORT_LAYOUT_MISMATCH");
    Ok(())
}

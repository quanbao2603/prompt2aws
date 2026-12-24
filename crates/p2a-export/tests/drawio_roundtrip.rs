//! Draw.io export/import round-trip tests, relative->absolute coordinate fidelity,
//! deflate_base64 (with URL-encoding) decoding, and opaque cell preservation.

use std::io::Write as _;

use base64::Engine as _;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use p2a_catalog::CatalogRegistry;
use p2a_export::{export_drawio, import_drawio, DrawioExportOptions, DrawioImportOptions};
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::projection::{DrawioCompression, ExportFidelity};
use p2a_schema::{parse_yaml, validate_document};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const OPAQUE_PLAIN: &str = include_str!("../../../fixtures/schema/drawio-plain-opaque.p2a.yaml");
const OPAQUE_COMPRESSED: &str =
    include_str!("../../../fixtures/schema/drawio-compressed-unsupported.p2a.yaml");

#[test]
fn golden_aws_drawio_roundtrip_preserves_counts_hierarchy_and_valid_schema() -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let exported = export_drawio(&doc, &layout, &registry, &DrawioExportOptions::default())?;
    let xml = exported.as_str()?;
    assert_eq!(exported.fidelity, ExportFidelity::Lossless);
    assert!(xml.contains("<mxfile "));
    // Edges must parent to root layer "1", never to the <diagram> id.
    assert!(xml.contains("edge=\"1\" parent=\"1\""));
    assert!(!xml.contains("edge=\"1\" parent=\"c-page_main\""));

    // Verify child geometry is relative to parent container (e.g. vpc_main inside aws_cloud).
    let aws_origin = layout.containers["aws_cloud"].outer_rect;
    let vpc_rect = layout.containers["vpc_main"].outer_rect;
    let expected_rel_x = vpc_rect.x - aws_origin.x;
    let expected_rel_y = vpc_rect.y - aws_origin.y;
    assert!(
        xml.contains(&format!("x=\"{expected_rel_x}\" y=\"{expected_rel_y}\"")),
        "vpc_main must be emitted with relative coordinates inside aws_cloud"
    );

    // Import back and verify full structural fidelity + valid canonical document.
    let imported = import_drawio(&exported.bytes, &DrawioImportOptions::default())?;
    assert!(imported.requires_approval);
    assert_eq!(imported.fidelity, ExportFidelity::Lossless);
    assert_eq!(imported.summary.containers_mapped, 9);
    assert_eq!(imported.summary.nodes_mapped, 27);
    assert_eq!(imported.summary.edges_mapped, 27);

    let report = validate_document(&imported.document);
    assert!(
        !report.has_errors(),
        "imported Draw.io document must pass schema validation: {:?}",
        report.issues
    );

    // Verify imported absolute override for vpc_main matches original LayoutResult!
    let imported_vpc = &imported.document.pages[0].layout_overrides.containers["vpc_main"];
    assert_eq!(imported_vpc.x, Some(f64::from(vpc_rect.x)));
    assert_eq!(imported_vpc.y, Some(f64::from(vpc_rect.y)));
    assert!(imported_vpc.pinned);

    // Every AWS node with a catalog_ref in Golden #1 must retain its exact entry_id on round-trip.
    let expected_entries: std::collections::BTreeMap<&str, &str> = doc.pages[0]
        .topology
        .nodes
        .iter()
        .filter_map(|n| {
            n.catalog_ref
                .as_ref()
                .map(|c| (n.id.as_str(), c.entry_id.as_str()))
        })
        .collect();
    assert_eq!(expected_entries.len(), 27);
    for node in &imported.document.pages[0].topology.nodes {
        let got = node.catalog_ref.as_ref().map(|c| c.entry_id.as_str());
        assert_eq!(
            got,
            expected_entries.get(node.id.as_str()).copied(),
            "catalog_ref mismatch after Draw.io round-trip for node '{}'",
            node.id
        );
    }
    Ok(())
}

#[test]
fn opaque_plain_and_compressed_fixtures_preserve_opaque_data_with_warnings() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;

    for (name, yaml, expect_warning_code) in [
        ("plain-opaque", OPAQUE_PLAIN, "OPAQUE_CELL_REEMITTED"),
        (
            "compressed-opaque",
            OPAQUE_COMPRESSED,
            "OPAQUE_PAGE_PRESERVED",
        ),
    ] {
        let doc = parse_yaml(yaml)?;
        let layout = layout_page(
            &doc,
            &doc.pages[0].id,
            &LayoutOptions::default(),
            &ApproxTextMeasurer,
            &|| false,
        )?;
        let exported = export_drawio(&doc, &layout, &registry, &DrawioExportOptions::default())?;
        assert_eq!(
            exported.fidelity,
            ExportFidelity::OpaquePreserved,
            "{name} must report OpaquePreserved fidelity"
        );
        assert!(
            exported.has_warning(expect_warning_code),
            "{name} must emit {expect_warning_code}"
        );
    }
    Ok(())
}

#[test]
fn imports_deflate_base64_url_encoded_payload_and_preserves_custom_opaque_shapes() -> TestResult {
    let raw_model = r#"<mxGraphModel><root>
        <mxCell id="0"/>
        <mxCell id="1" parent="0"/>
        <mxCell id="n_child" value="App" style="rounded=1;" vertex="1" parent="c_vpc">
            <mxGeometry x="30" y="40" width="64" height="64" as="geometry"/>
        </mxCell>
        <mxCell id="c_vpc" value="VPC" style="container=1;p2a_kind=vpc;" vertex="1" parent="1">
            <mxGeometry x="100" y="200" width="300" height="200" as="geometry"/>
        </mxCell>
        <mxCell id="custom_banner" value="Logo" style="shape=image;image=data:image/png,abc;" vertex="1" parent="1">
            <mxGeometry x="10" y="10" width="120" height="40" as="geometry"/>
        </mxCell>
    </root></mxGraphModel>"#;

    // URL-encode minimal `<`, `>`, `"`, ` ` to simulate real app.diagrams.net deflate_base64 payload.
    let url_encoded = raw_model
        .replace('%', "%25")
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace('"', "%22")
        .replace(' ', "%20");

    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(url_encoded.as_bytes())?;
    let deflated = enc.finish()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(deflated);

    let mxfile = format!(
        "<mxfile version=\"24.0\"><diagram id=\"d1\" name=\"Test\">{b64}</diagram></mxfile>"
    );
    let imported = import_drawio(mxfile.as_bytes(), &DrawioImportOptions::default())?;

    let proj = imported.document.pages[0]
        .projections
        .drawio
        .as_ref()
        .ok_or("missing drawio projection")?;
    assert_eq!(proj.compression, DrawioCompression::DeflateBase64);
    assert_eq!(imported.fidelity, ExportFidelity::OpaquePreserved);
    assert_eq!(imported.summary.containers_mapped, 1);
    assert_eq!(imported.summary.nodes_mapped, 1);
    assert_eq!(imported.summary.opaque_cells_preserved, 1);
    assert!(imported.has_warning("OPAQUE_SHAPE_PRESERVED"));

    // Child appeared BEFORE parent in XML -> absolute coords must still equal (130, 240)!
    let child_ov = &imported.document.pages[0].layout_overrides.nodes["n_child"];
    assert_eq!(child_ov.x, Some(130.0));
    assert_eq!(child_ov.y, Some(240.0));

    let report = validate_document(&imported.document);
    assert!(
        !report.has_errors(),
        "unexpected errors: {:?}",
        report.issues
    );
    Ok(())
}

#[test]
fn drawio_import_uses_canonical_aws_catalog_id_for_fallback_and_legacy_styles() -> TestResult {
    let raw_mxfile = r#"<mxfile version="24.0"><diagram id="d1" name="CatalogCheck"><mxGraphModel><root>
        <mxCell id="0"/>
        <mxCell id="1" parent="0"/>
        <mxCell id="c_cloud" value="AWS Cloud" style="container=1;p2a_kind=aws_cloud;" vertex="1" parent="1">
            <mxGeometry x="0" y="0" width="600" height="400" as="geometry"/>
        </mxCell>
        <mxCell id="c_vpc" value="VPC" style="container=1;p2a_kind=vpc;" vertex="1" parent="c_cloud">
            <mxGeometry x="20" y="20" width="400" height="300" as="geometry"/>
        </mxCell>
        <mxCell id="c_priv" value="Private Subnet" style="container=1;p2a_kind=private_subnet;" vertex="1" parent="c_vpc">
            <mxGeometry x="20" y="20" width="200" height="150" as="geometry"/>
        </mxCell>
        <mxCell id="n_s3_fallback" value="S3 Bucket" style="rounded=1;p2a_entry_id=service:storage:amazon-simple-storage-service;" vertex="1" parent="c_priv">
            <mxGeometry x="30" y="30" width="64" height="64" as="geometry"/>
        </mxCell>
        <mxCell id="n_lambda_legacy" value="Lambda" style="rounded=1;p2a_catalog_id=aws-official;p2a_entry_id=service:compute:aws-lambda;" vertex="1" parent="c_cloud">
            <mxGeometry x="450" y="50" width="64" height="64" as="geometry"/>
        </mxCell>
        <mxCell id="n_custom" value="Custom" style="rounded=1;p2a_catalog_id=custom-icons;p2a_entry_id=custom:widget;" vertex="1" parent="c_cloud">
            <mxGeometry x="450" y="160" width="64" height="64" as="geometry"/>
        </mxCell>
    </root></mxGraphModel></diagram></mxfile>"#;

    let imported = import_drawio(raw_mxfile.as_bytes(), &DrawioImportOptions::default())?;
    let nodes = &imported.document.pages[0].topology.nodes;

    let s3 = nodes
        .iter()
        .find(|n| n.id == "n_s3_fallback")
        .ok_or("missing n_s3_fallback")?;
    assert_eq!(
        s3.catalog_ref.as_ref().map(|c| c.catalog_id.as_str()),
        Some(p2a_schema::AWS_CATALOG_ID)
    );
    assert_eq!(s3.parent.as_deref(), Some("c_priv"));

    let lambda = nodes
        .iter()
        .find(|n| n.id == "n_lambda_legacy")
        .ok_or("missing n_lambda_legacy")?;
    assert_eq!(
        lambda.catalog_ref.as_ref().map(|c| c.catalog_id.as_str()),
        Some(p2a_schema::AWS_CATALOG_ID)
    );

    let custom = nodes
        .iter()
        .find(|n| n.id == "n_custom")
        .ok_or("missing n_custom")?;
    assert_eq!(
        custom.catalog_ref.as_ref().map(|c| c.catalog_id.as_str()),
        Some("custom-icons")
    );
    Ok(())
}

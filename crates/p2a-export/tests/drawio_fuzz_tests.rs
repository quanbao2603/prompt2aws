//! P2 Draw.io XML parser fuzz & resource-budget resilience tests.

use p2a_export::{import_drawio, DrawioImportOptions};

#[test]
fn drawio_import_fuzz_resilience_blocks_xxe_malformed_and_oversized_xml_without_panic() {
    let opts = DrawioImportOptions::default();

    let xxe = br#"<?xml version="1.0"?>
<!DOCTYPE foo [
  <!ENTITY xxe SYSTEM "file:///etc/passwd">
]>
<mxfile><diagram id="d1" name="Main"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="2" value="&xxe;" vertex="1" parent="1"><mxGeometry x="0" y="0" width="80" height="80" as="geometry"/></mxCell></root></mxGraphModel></diagram></mxfile>"#;

    let deep_xml = format!(
        "<mxfile>{}{}</mxfile>",
        "<g>".repeat(200),
        "</g>".repeat(200)
    );
    let oversized_xml = format!("<mxfile>{}</mxfile>", "A".repeat(12 * 1024 * 1024));
    let unclosed = b"<mxfile><diagram><mxGraphModel><root><mxCell id=\"2\" value=\"unclosed";
    let random_garbage = b"\0\x01\x02<<>>&&;\"'not-xml-at-all";

    // None of these payloads may panic; XXE must never expand external file entities; oversized must error cleanly.
    let _ = import_drawio(b"", &opts);
    let _ = import_drawio(unclosed, &opts);
    let _ = import_drawio(random_garbage, &opts);
    let _ = import_drawio(deep_xml.as_bytes(), &opts);

    if let Ok(xxe_out) = import_drawio(xxe, &opts) {
        let serialized = serde_json::to_string(&xxe_out.document).unwrap_or_default();
        assert!(
            !serialized.contains("root:x:0:0"),
            "XXE entity must never be expanded"
        );
    }

    assert!(
        import_drawio(oversized_xml.as_bytes(), &opts).is_err(),
        "oversized XML exceeding parser budget must fail cleanly"
    );
}

#[test]
fn drawio_import_enforces_max_cells_resource_budget() {
    use p2a_export::{export_error_codes, ExportError, DEFAULT_MAX_DRAWIO_CELLS};

    assert_eq!(
        DrawioImportOptions::default().max_cells,
        DEFAULT_MAX_DRAWIO_CELLS
    );

    // Build an XML payload with 6 <mxCell> elements (2 root + 4 vertices).
    let mut cells = String::from(r#"<mxCell id="0"/><mxCell id="1" parent="0"/>"#);
    for idx in 2..6 {
        cells.push_str(&format!(
            r#"<mxCell id="n{idx}" value="Node {idx}" vertex="1" parent="1"><mxGeometry x="0" y="0" width="64" height="64" as="geometry"/></mxCell>"#
        ));
    }
    let xml = format!(
        r#"<mxfile><diagram id="d1" name="Budget"><mxGraphModel><root>{cells}</root></mxGraphModel></diagram></mxfile>"#
    );

    // Exact cap of 6 cells succeeds.
    let ok = import_drawio(
        xml.as_bytes(),
        &DrawioImportOptions {
            max_cells: 6,
            ..DrawioImportOptions::default()
        },
    );
    assert!(ok.is_ok(), "6 cells within max_cells=6 should succeed");

    // Cap of 5 cells rejects with coded ExportError::LimitExceeded.
    let err = import_drawio(
        xml.as_bytes(),
        &DrawioImportOptions {
            max_cells: 5,
            ..DrawioImportOptions::default()
        },
    );
    assert!(matches!(
        err,
        Err(ExportError::LimitExceeded {
            limit: "drawio_max_cells",
            actual: 6,
            max: 5,
        })
    ));
    if let Err(e) = err {
        assert_eq!(e.error_code(), export_error_codes::LIMIT_EXCEEDED);
        assert!(!e.is_retryable());
    }
}

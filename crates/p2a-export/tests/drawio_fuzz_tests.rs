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

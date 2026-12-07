//! Desktop IPC parity tests for canonical YAML/JSON, multi-page Draw.io export, and IaC preview (`WLP-4`).

use p2a_application::MAX_IAC_PREVIEW_BYTES;
use p2a_infrastructure::AppContainer;
use p2a_schema::{fingerprint_topology, parse_json, parse_yaml, ArchitectureDocument};
use prompt2aws_desktop::DesktopIpcBridge;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_desktop_wlp4_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn desktop_ipc_export_yaml_json_drawio_multipage() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("export");
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);

    let created =
        bridge.cmd_create_from_sample("shorthand_single_page", Some("desk_wlp4".to_string()), None);
    assert!(created.ok, "create failed: {:?}", created.error_message);
    let mut doc: ArchitectureDocument = serde_json::from_value(
        created
            .data
            .as_ref()
            .map(|d| d["document"].clone())
            .unwrap_or_default(),
    )?;
    let mut page2 = doc.pages[0].clone();
    page2.id = "page_2".to_string();
    page2.name = "Secondary".to_string();
    doc.pages.push(page2);
    let expected_rev = doc.document_revision;
    doc.document_revision = expected_rev + 1;
    let saved = bridge.cmd_save_document(Some(expected_rev), &doc, "add page 2");
    assert!(saved.ok, "save failed: {:?}", saved.error_message);
    let expected_fp = fingerprint_topology(&doc)?;

    let yaml_resp = bridge.p2a_export_artifact("desk_wlp4", "yaml", None, None, None, false);
    assert!(
        yaml_resp.ok,
        "yaml export failed: {:?}",
        yaml_resp.error_message
    );
    let yaml_text = yaml_resp
        .data
        .as_ref()
        .and_then(|d| d["content"]["data"].as_str())
        .ok_or("missing yaml data")?;
    assert_eq!(fingerprint_topology(&parse_yaml(yaml_text)?)?, expected_fp);

    let json_resp = bridge.p2a_export_artifact("desk_wlp4", "json", None, None, None, false);
    assert!(
        json_resp.ok,
        "json export failed: {:?}",
        json_resp.error_message
    );
    let json_text = json_resp
        .data
        .as_ref()
        .and_then(|d| d["content"]["data"].as_str())
        .ok_or("missing json data")?;
    assert_eq!(fingerprint_topology(&parse_json(json_text)?)?, expected_fp);

    let mp_resp =
        bridge.p2a_export_artifact("desk_wlp4", "drawio_multipage", None, None, None, false);
    assert!(
        mp_resp.ok,
        "drawio_multipage failed: {:?}",
        mp_resp.error_message
    );
    let xml = mp_resp
        .data
        .as_ref()
        .and_then(|d| d["content"]["data"].as_str())
        .ok_or("missing drawio xml")?;
    assert_eq!(xml.matches("<diagram ").count(), 2);

    let bad = bridge.p2a_export_artifact("desk_wlp4", "docx", None, None, None, false);
    assert!(!bad.ok);
    assert_eq!(bad.error_code.as_deref(), Some("INVALID_FORMAT"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn desktop_ipc_import_iac_preview_layouts_and_limits() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("iac_preview");
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);

    let ok_resp = bridge.p2a_import_iac_preview(
        "terraform",
        Some("desk_tf"),
        "resource \"aws_vpc\" \"main\" { cidr_block = \"10.0.0.0/16\" }",
    );
    assert!(ok_resp.ok, "preview failed: {:?}", ok_resp.error_message);
    let data = ok_resp.data.as_ref().ok_or("missing preview data")?;
    assert_eq!(data["requires_approval"], true);
    assert!(data["page_layouts"]
        .as_array()
        .is_some_and(|a| !a.is_empty()));
    assert!(data["layout_unavailable_reason"].is_null());

    let blocked = bridge.p2a_import_iac_preview(
        "terraform",
        Some("desk_blocked"),
        "resource \"aws_subnet\" \"orphan\" { cidr_block = \"10.0.1.0/24\" }",
    );
    assert!(blocked.ok);
    let bdata = blocked.data.as_ref().ok_or("missing blocked data")?;
    assert_eq!(bdata["page_layouts"].as_array().map(|a| a.len()), Some(0));
    assert!(bdata["layout_unavailable_reason"].as_str().is_some());

    let huge = "a".repeat(MAX_IAC_PREVIEW_BYTES + 1);
    let too_big = bridge.p2a_import_iac_preview("terraform", Some("huge"), &huge);
    assert!(!too_big.ok);
    assert_eq!(
        too_big.error_code.as_deref(),
        Some("PREVIEW_SIZE_LIMIT_EXCEEDED")
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

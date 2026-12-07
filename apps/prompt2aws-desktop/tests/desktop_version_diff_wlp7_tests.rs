//! Desktop IPC parity tests for `p2a_get_version_diff` (`WLP-7`).

use p2a_infrastructure::AppContainer;
use p2a_schema::ArchitectureDocument;
use prompt2aws_desktop::DesktopIpcBridge;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_desktop_wlp7_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn desktop_ipc_get_version_diff_returns_diff_and_layouts() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = temp_dir("diff");
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);

    let created =
        bridge.cmd_create_from_sample("shorthand_single_page", Some("desk_wlp7".to_string()), None);
    assert!(created.ok, "create failed: {:?}", created.error_message);
    let data0 = created.data.as_ref().ok_or("missing create data")?;
    let ver0_id = data0["version"]["version_id"]
        .as_str()
        .ok_or("missing version_id")?
        .to_string();

    let mut doc: ArchitectureDocument = serde_json::from_value(data0["document"].clone())?;
    let rev = doc.document_revision;
    doc.document_revision = rev + 1;
    doc.pages[0].topology.nodes[0].label = "Updated Desktop Node".to_string();
    let saved = bridge.cmd_save_document(Some(rev), &doc, "Rename node");
    assert!(saved.ok, "save failed: {:?}", saved.error_message);

    let diff_resp = bridge.p2a_get_version_diff("desk_wlp7", &ver0_id);
    assert!(
        diff_resp.ok,
        "p2a_get_version_diff failed: {:?}",
        diff_resp.error_message
    );
    let diff = diff_resp.data.as_ref().ok_or("missing diff data")?;
    assert_eq!(diff["api_version"], "v1");
    assert_eq!(diff["document_id"], "desk_wlp7");
    assert_eq!(diff["live_revision"], 1);
    assert_eq!(diff["version_id"], ver0_id);
    assert_eq!(diff["version_revision"], 0);
    assert_eq!(diff["summary"]["updated_nodes"], 1);
    assert!(diff["page_layouts"]
        .as_array()
        .is_some_and(|a| !a.is_empty()));
    assert!(diff["layout_unavailable_reason"].is_null());

    let missing = bridge.p2a_get_version_diff("desk_wlp7", "ver_nonexistent");
    assert!(!missing.ok);
    assert_eq!(missing.error_code.as_deref(), Some("VERSION_NOT_FOUND"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

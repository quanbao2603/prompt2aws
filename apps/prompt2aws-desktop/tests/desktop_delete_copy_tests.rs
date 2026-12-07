//! Desktop IPC tests for approval-gated document delete & save-copy with custom title (`WLP-2`).

use p2a_infrastructure::AppContainer;
use p2a_ports::ApprovalToken;
use prompt2aws_desktop::DesktopIpcBridge;

fn temp_test_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_desktop_wlp2_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn desktop_ipc_delete_document_approval_and_save_copy_custom_title() {
    let dir = temp_test_dir("del_copy");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bridge = DesktopIpcBridge::from_container(&container);

    let created = bridge.cmd_create_from_sample("blank", Some("desk_src".to_string()), None);
    assert!(created.ok, "create failed: {:?}", created.error_message);

    // 1. Save copy with custom title & default title & invalid blank title.
    let copy_custom =
        bridge.p2a_save_copy("desk_src", Some("  Desktop Custom Title  ".to_string()));
    assert!(
        copy_custom.ok,
        "custom copy failed: {:?}",
        copy_custom.error_message
    );
    assert_eq!(
        copy_custom
            .data
            .as_ref()
            .and_then(|d| d["document"]["meta"]["title"].as_str()),
        Some("Desktop Custom Title")
    );

    let copy_default = bridge.cmd_save_copy("desk_src", None);
    assert!(copy_default.ok);
    let copy_default_id = copy_default
        .data
        .as_ref()
        .and_then(|d| d["summary"]["id"].as_str())
        .unwrap_or_default()
        .to_string();
    assert!(!copy_default_id.is_empty());

    let copy_blank = bridge.p2a_save_copy("desk_src", Some("   ".to_string()));
    assert!(!copy_blank.ok);
    assert_eq!(copy_blank.error_code.as_deref(), Some("INVALID_TITLE"));

    // 2. Delete without approval token -> APP_APPROVAL_REQUIRED.
    let no_tok = bridge.p2a_delete_document("desk_src", 0, None);
    assert!(!no_tok.ok);
    assert_eq!(no_tok.error_code.as_deref(), Some("APP_APPROVAL_REQUIRED"));

    // 3. Request delete approval at stale revision -> APP_EDIT_GATE_CONFLICT.
    let stale_chal = bridge.p2a_request_delete_approval("desk_src", 99);
    assert!(!stale_chal.ok);
    assert_eq!(
        stale_chal.error_code.as_deref(),
        Some("APP_EDIT_GATE_CONFLICT")
    );

    // 4. Request valid delete approval for `desk_src` at rev 0.
    let chal = bridge.p2a_request_delete_approval("desk_src", 0);
    assert!(chal.ok, "challenge failed: {:?}", chal.error_message);
    let tok: ApprovalToken = serde_json::from_value(
        chal.data
            .as_ref()
            .map(|d| d["approval_token"].clone())
            .unwrap_or_default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    // 5. Cross-document token rejection (`desk_src` token on `copy_default_id`).
    let cross_doc = bridge.p2a_delete_document(&copy_default_id, 0, Some(&tok));
    assert!(!cross_doc.ok);
    assert_eq!(
        cross_doc.error_code.as_deref(),
        Some("APP_APPROVAL_REJECTED")
    );

    // 6. Valid delete succeeds and removes document.
    let del_ok = bridge.p2a_delete_document("desk_src", 0, Some(&tok));
    assert!(del_ok.ok, "delete failed: {:?}", del_ok.error_message);
    assert_eq!(
        del_ok
            .data
            .as_ref()
            .and_then(|d| d["deleted"]["id"].as_str()),
        Some("desk_src")
    );
    assert!(!bridge.cmd_get_document("desk_src").ok);

    // 7. Re-create `desk_src` and replay same token -> rejected.
    assert!(
        bridge
            .cmd_create_from_sample("blank", Some("desk_src".to_string()), None)
            .ok
    );
    let replay = bridge.p2a_delete_document("desk_src", 0, Some(&tok));
    assert!(!replay.ok);
    assert_eq!(replay.error_code.as_deref(), Some("APP_APPROVAL_REJECTED"));

    let _ = std::fs::remove_dir_all(&dir);
}

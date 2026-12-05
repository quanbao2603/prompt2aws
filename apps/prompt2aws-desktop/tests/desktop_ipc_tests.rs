//! Integration tests for `prompt2aws-desktop` in-process IPC bridge & workspace confinement.

use p2a_application::ExportFormat;
use p2a_infrastructure::AppContainer;
use p2a_schema::parse_yaml;
use prompt2aws_desktop::DesktopIpcBridge;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn desktop_ipc_runs_offline_in_process_and_blocks_path_traversal() {
    fn assert_tauri_state_compatible<T: Send + Sync + 'static>() {}
    assert_tauri_state_compatible::<DesktopIpcBridge>();

    let dir = std::env::temp_dir().join("p2a_phase9_desktop_ipc_tests");
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bridge = DesktopIpcBridge::from_container(&container);
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let saved = bridge.cmd_save_document(None, &doc, "Desktop open");
    assert!(saved.ok);
    let ver0_id = saved
        .data
        .as_ref()
        .and_then(|d| d["version"]["version_id"].as_str())
        .unwrap_or_default()
        .to_string();
    assert!(!ver0_id.is_empty());

    let listed = bridge.cmd_list_documents();
    assert!(listed.ok);

    // Save a second revision so we can verify signed restore_version & target_version_revision.
    let mut doc_v1 = doc.clone();
    doc_v1.document_revision = 1;
    doc_v1.meta.title = "Updated Desktop Title".to_string();
    let saved_v1 = bridge.cmd_save_document(Some(0), &doc_v1, "Desktop rename");
    assert!(saved_v1.ok);

    // Unapproved restore MUST be rejected!
    let unapproved_restore = bridge.cmd_restore_version(&doc.meta.id, &ver0_id, 1, false);
    assert!(!unapproved_restore.ok);
    assert_eq!(
        unapproved_restore.error_code.as_deref(),
        Some("APP_APPROVAL_REQUIRED")
    );

    // Approved restore signs & verifies ApprovalToken via services.approval_verifier and returns target_version_revision=0.
    let ok_restore = bridge.cmd_restore_version(&doc.meta.id, &ver0_id, 1, true);
    assert!(ok_restore.ok);
    assert_eq!(
        ok_restore
            .data
            .as_ref()
            .and_then(|d| d["target_version_revision"].as_u64()),
        Some(0)
    );

    let laid_out = bridge.cmd_layout_document(&doc.meta.id);
    assert!(laid_out.ok);

    let tf = bridge.cmd_generate_terraform(&doc.meta.id);
    assert!(tf.ok);

    let sim = bridge.cmd_simulate(&doc.meta.id, 42);
    assert!(sim.ok);
    assert!(sim
        .data
        .as_ref()
        .and_then(|d| d["provenance"]["catalog_content_hash"].as_str())
        .is_some());

    let workbench = bridge.cmd_workbench_snapshot(&doc.meta.id, 42);
    assert!(workbench.ok);

    // Path traversal outside workspace MUST be blocked.
    let bad_export = bridge.cmd_export_to_workspace(&doc.meta.id, ExportFormat::Svg, "../evil.svg");
    assert!(!bad_export.ok);
    assert_eq!(
        bad_export.error_code.as_deref(),
        Some("DESKTOP_PATH_TRAVERSAL")
    );

    let ok_export =
        bridge.cmd_export_to_workspace(&doc.meta.id, ExportFormat::Svg, "out/desktop.svg");
    assert!(ok_export.ok);

    let _ = std::fs::remove_dir_all(&dir);
}

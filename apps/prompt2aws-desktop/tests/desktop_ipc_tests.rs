//! Integration tests for `prompt2aws-desktop` in-process IPC bridge & workspace confinement.

use std::sync::Arc;

use p2a_application::ExportFormat;
use p2a_infrastructure::RuntimeWiring;
use p2a_schema::parse_yaml;
use prompt2aws_desktop::DesktopIpcBridge;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn desktop_ipc_runs_offline_in_process_and_blocks_path_traversal() {
    let dir = std::env::temp_dir().join("p2a_phase9_desktop_ipc_tests");
    let _ = std::fs::remove_dir_all(&dir);
    let wiring = Arc::new(
        RuntimeWiring::initialize_in_memory(&dir)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let bridge = DesktopIpcBridge::new(wiring);
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let saved = bridge.cmd_save_document(None, &doc, "Desktop open");
    assert!(saved.ok);

    let laid_out = bridge.cmd_layout_document(&doc.meta.id);
    assert!(laid_out.ok);

    let workbench = bridge.cmd_workbench_snapshot(&doc.meta.id, 42);
    assert!(workbench.ok);

    // Path traversal outside workspace MUST be blocked.
    let bad_export = bridge.cmd_export_to_workspace(&doc.meta.id, ExportFormat::Svg, "../evil.svg");
    assert!(!bad_export.ok);

    let ok_export =
        bridge.cmd_export_to_workspace(&doc.meta.id, ExportFormat::Svg, "out/desktop.svg");
    assert!(ok_export.ok);

    let _ = std::fs::remove_dir_all(&dir);
}

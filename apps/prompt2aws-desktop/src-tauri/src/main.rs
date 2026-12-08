//! Tauri v2 GUI entrypoint delegating all business commands in-process to `DesktopIpcBridge`
//! wired via the single composition root `AppContainer` (never opens a TCP listening port by
//! default; strict CSP in `tauri.conf.json`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod commands_extra;
mod commands_pages;

use std::sync::Arc;

use p2a_infrastructure::{log_redacted_stderr, AppContainer, AppContainerConfig, P2aConfig};
use prompt2aws_desktop::DesktopIpcBridge;

use commands::{
    cmd_add_element_atomic, cmd_apply_layout_patch, cmd_apply_topology_patch,
    cmd_auto_layout_atomic, cmd_create_from_sample, cmd_delete_document,
    cmd_duplicate_elements_atomic, cmd_export_artifact, cmd_export_to_workspace,
    cmd_get_catalog_icon, cmd_get_catalog_metadata, cmd_get_document, cmd_health,
    cmd_import_drawio, cmd_import_yaml, cmd_layout_document, cmd_list_documents,
    cmd_list_versions, cmd_redo_document, cmd_request_delete_approval, cmd_reset_sample,
    cmd_restore_version, cmd_save_copy, cmd_save_document, cmd_search_catalog, cmd_sync_catalog,
    cmd_undo_document, DesktopAppState,
};
use commands_extra::{
    cmd_ai_commit, cmd_ai_propose, cmd_apply_drift_sync, cmd_clear_chat_messages,
    cmd_compare_drift, cmd_compare_drift_path, cmd_decide_mcp_proposal,
    cmd_decide_workspace_mcp_proposal, cmd_delete_byok_session, cmd_delete_session_model,
    cmd_estimate_pricing, cmd_generate_terraform, cmd_get_byok_status, cmd_get_version_diff,
    cmd_import_iac_preview, cmd_list_chat_messages, cmd_list_mcp_proposals,
    cmd_list_session_models, cmd_list_workspace_iac_files, cmd_list_workspace_mcp_proposals,
    cmd_preview_autofix, cmd_preview_mcp_proposal, cmd_preview_workspace_mcp_proposal,
    cmd_review_document, cmd_save_session_model, cmd_set_byok_session, cmd_simulate,
    cmd_validate_iac, cmd_workbench_snapshot,
};
use commands_pages::{
    cmd_add_page, cmd_commit_replace_document, cmd_delete_page, cmd_move_node_parent_atomic,
    cmd_preview_replace_document, cmd_rename_page,
};

fn main() {
    let cfg = P2aConfig::default().with_env_overrides();
    let container = match AppContainer::build(AppContainerConfig::from_p2a_config(cfg)) {
        Ok(c) => c,
        Err(err) => {
            log_redacted_stderr(
                "ERROR",
                "desktop",
                &format!("prompt2aws-desktop failed to initialize runtime: {err}"),
            );
            return;
        }
    };
    let state = DesktopAppState {
        bridge: Arc::new(DesktopIpcBridge::from_container(&container)),
    };
    if let Err(err) = tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            cmd_health,
            cmd_list_documents,
            cmd_get_document,
            cmd_save_document,
            cmd_preview_replace_document,
            cmd_commit_replace_document,
            cmd_request_delete_approval,
            cmd_delete_document,
            cmd_add_page,
            cmd_rename_page,
            cmd_delete_page,
            cmd_create_from_sample,
            cmd_reset_sample,
            cmd_save_copy,
            cmd_import_yaml,
            cmd_import_drawio,
            cmd_layout_document,
            cmd_apply_layout_patch,
            cmd_apply_topology_patch,
            cmd_add_element_atomic,
            cmd_move_node_parent_atomic,
            cmd_auto_layout_atomic,
            cmd_duplicate_elements_atomic,
            cmd_list_versions,
            cmd_get_version_diff,
            cmd_restore_version,
            cmd_undo_document,
            cmd_redo_document,
            cmd_export_artifact,
            cmd_export_to_workspace,
            cmd_search_catalog,
            cmd_get_catalog_metadata,
            cmd_get_catalog_icon,
            cmd_sync_catalog,
            cmd_generate_terraform,
            cmd_estimate_pricing,
            cmd_simulate,
            cmd_workbench_snapshot,
            cmd_review_document,
            cmd_preview_autofix,
            cmd_validate_iac,
            cmd_compare_drift,
            cmd_list_workspace_iac_files,
            cmd_compare_drift_path,
            cmd_apply_drift_sync,
            cmd_import_iac_preview,
            cmd_list_chat_messages,
            cmd_clear_chat_messages,
            cmd_list_session_models,
            cmd_save_session_model,
            cmd_delete_session_model,
            cmd_get_byok_status,
            cmd_set_byok_session,
            cmd_delete_byok_session,
            cmd_ai_propose,
            cmd_ai_commit,
            cmd_list_mcp_proposals,
            cmd_preview_mcp_proposal,
            cmd_decide_mcp_proposal,
            cmd_list_workspace_mcp_proposals,
            cmd_preview_workspace_mcp_proposal,
            cmd_decide_workspace_mcp_proposal,
        ])
        .run(tauri::generate_context!())
    {
        log_redacted_stderr(
            "ERROR",
            "desktop",
            &format!("prompt2aws-desktop runtime error: {err}"),
        );
    }
}

//! Tauri v2 GUI entrypoint delegating all business commands in-process to `DesktopIpcBridge`
//! (never opens a TCP listening port by default; strict CSP in `tauri.conf.json`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use p2a_application::ExportFormat;
use p2a_infrastructure::{P2aConfig, RuntimeWiring};
use p2a_schema::{ArchitectureDocument, LayoutPatch};
use prompt2aws_desktop::{DesktopIpcBridge, DesktopIpcResponse};
use tauri::State;

struct DesktopAppState {
    bridge: DesktopIpcBridge,
}

#[tauri::command]
fn cmd_list_documents(state: State<'_, DesktopAppState>) -> DesktopIpcResponse {
    state.bridge.cmd_list_documents()
}

#[tauri::command]
fn cmd_save_document(
    state: State<'_, DesktopAppState>,
    expected_revision: Option<u64>,
    document: ArchitectureDocument,
    summary: String,
) -> DesktopIpcResponse {
    state
        .bridge
        .cmd_save_document(expected_revision, &document, &summary)
}

#[tauri::command]
fn cmd_layout_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> DesktopIpcResponse {
    state.bridge.cmd_layout_document(&document_id)
}

#[tauri::command]
fn cmd_apply_layout_patch(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_revision: u64,
    patch: LayoutPatch,
) -> DesktopIpcResponse {
    state
        .bridge
        .cmd_apply_layout_patch(&document_id, expected_revision, &patch)
}

#[tauri::command]
fn cmd_export_to_workspace(
    state: State<'_, DesktopAppState>,
    document_id: String,
    format: String,
    out_relative_path: String,
) -> DesktopIpcResponse {
    let fmt = match format.trim().to_ascii_lowercase().as_str() {
        "png" => ExportFormat::Png,
        "drawio" => ExportFormat::Drawio,
        "mermaid" => ExportFormat::Mermaid,
        _ => ExportFormat::Svg,
    };
    state
        .bridge
        .cmd_export_to_workspace(&document_id, fmt, &out_relative_path)
}

#[tauri::command]
fn cmd_workbench_snapshot(
    state: State<'_, DesktopAppState>,
    document_id: String,
    seed: Option<u64>,
) -> DesktopIpcResponse {
    state
        .bridge
        .cmd_workbench_snapshot(&document_id, seed.unwrap_or(42))
}

#[tauri::command]
fn cmd_restore_version(
    state: State<'_, DesktopAppState>,
    document_id: String,
    version_id: String,
    expected_revision: u64,
    approved: bool,
) -> DesktopIpcResponse {
    state
        .bridge
        .cmd_restore_version(&document_id, &version_id, expected_revision, approved)
}

fn main() {
    let cfg = P2aConfig::default().with_env_overrides();
    let wiring = match RuntimeWiring::initialize(cfg) {
        Ok(w) => Arc::new(w),
        Err(err) => {
            eprintln!("prompt2aws-desktop failed to initialize runtime: {err}");
            return;
        }
    };
    let state = DesktopAppState {
        bridge: DesktopIpcBridge::new(wiring),
    };

    if let Err(err) = tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            cmd_list_documents,
            cmd_save_document,
            cmd_layout_document,
            cmd_apply_layout_patch,
            cmd_export_to_workspace,
            cmd_workbench_snapshot,
            cmd_restore_version,
        ])
        .run(tauri::generate_context!())
    {
        eprintln!("prompt2aws-desktop runtime error: {err}");
    }
}

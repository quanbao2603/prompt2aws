//! Tauri v2 GUI entrypoint delegating all business commands in-process to `DesktopIpcBridge`
//! wired via the single composition root `AppContainer` (never opens a TCP listening port by
//! default; strict CSP in `tauri.conf.json`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use p2a_application::ExportFormat;
use p2a_infrastructure::{log_redacted_stderr, AppContainer, AppContainerConfig, P2aConfig};
use p2a_schema::{ArchitectureDocument, LayoutPatch};
use prompt2aws_desktop::{DesktopIpcBridge, DesktopIpcResponse};
use tauri::State;

struct DesktopAppState {
    bridge: Arc<DesktopIpcBridge>,
}

async fn run_blocking_ipc<F>(f: F) -> DesktopIpcResponse
where
    F: FnOnce() -> DesktopIpcResponse + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(resp) => resp,
        Err(err) => DesktopIpcResponse::err(
            "DESKTOP_JOIN_ERROR",
            format!("blocking desktop task failed: {err}"),
        ),
    }
}

#[tauri::command]
async fn cmd_list_documents(state: State<'_, DesktopAppState>) -> Result<DesktopIpcResponse, ()> {
    let bridge = Arc::clone(&state.bridge);
    Ok(run_blocking_ipc(move || bridge.cmd_list_documents()).await)
}

#[tauri::command]
async fn cmd_save_document(
    state: State<'_, DesktopAppState>,
    expected_revision: Option<u64>,
    document: ArchitectureDocument,
    summary: String,
) -> Result<DesktopIpcResponse, ()> {
    let bridge = Arc::clone(&state.bridge);
    Ok(
        run_blocking_ipc(move || bridge.cmd_save_document(expected_revision, &document, &summary))
            .await,
    )
}

#[tauri::command]
async fn cmd_layout_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> Result<DesktopIpcResponse, ()> {
    let bridge = Arc::clone(&state.bridge);
    Ok(run_blocking_ipc(move || bridge.cmd_layout_document(&document_id)).await)
}

#[tauri::command]
async fn cmd_apply_layout_patch(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_revision: u64,
    patch: LayoutPatch,
) -> Result<DesktopIpcResponse, ()> {
    let bridge = Arc::clone(&state.bridge);
    Ok(run_blocking_ipc(move || {
        bridge.cmd_apply_layout_patch(&document_id, expected_revision, &patch)
    })
    .await)
}

#[tauri::command]
async fn cmd_export_to_workspace(
    state: State<'_, DesktopAppState>,
    document_id: String,
    format: String,
    out_relative_path: String,
) -> Result<DesktopIpcResponse, ()> {
    let fmt = match format.trim().to_ascii_lowercase().as_str() {
        "svg" => ExportFormat::Svg,
        "png" => ExportFormat::Png,
        "drawio" => ExportFormat::Drawio,
        "mermaid" => ExportFormat::Mermaid,
        other => {
            return Ok(DesktopIpcResponse::err(
                "INVALID_FORMAT",
                format!(
                    "unsupported export format '{other}'; expected svg | png | drawio | mermaid"
                ),
            ));
        }
    };
    let bridge = Arc::clone(&state.bridge);
    Ok(run_blocking_ipc(move || {
        bridge.cmd_export_to_workspace(&document_id, fmt, &out_relative_path)
    })
    .await)
}

#[tauri::command]
async fn cmd_generate_terraform(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> Result<DesktopIpcResponse, ()> {
    let bridge = Arc::clone(&state.bridge);
    Ok(run_blocking_ipc(move || bridge.cmd_generate_terraform(&document_id)).await)
}

#[tauri::command]
async fn cmd_simulate(
    state: State<'_, DesktopAppState>,
    document_id: String,
    seed: Option<u64>,
) -> Result<DesktopIpcResponse, ()> {
    let bridge = Arc::clone(&state.bridge);
    Ok(run_blocking_ipc(move || bridge.cmd_simulate(&document_id, seed.unwrap_or(42))).await)
}

#[tauri::command]
async fn cmd_workbench_snapshot(
    state: State<'_, DesktopAppState>,
    document_id: String,
    seed: Option<u64>,
) -> Result<DesktopIpcResponse, ()> {
    let bridge = Arc::clone(&state.bridge);
    Ok(
        run_blocking_ipc(move || bridge.cmd_workbench_snapshot(&document_id, seed.unwrap_or(42)))
            .await,
    )
}

#[tauri::command]
async fn cmd_restore_version(
    state: State<'_, DesktopAppState>,
    document_id: String,
    version_id: String,
    expected_revision: u64,
    approved: bool,
) -> Result<DesktopIpcResponse, ()> {
    let bridge = Arc::clone(&state.bridge);
    Ok(run_blocking_ipc(move || {
        bridge.cmd_restore_version(&document_id, &version_id, expected_revision, approved)
    })
    .await)
}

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
            cmd_list_documents,
            cmd_save_document,
            cmd_layout_document,
            cmd_apply_layout_patch,
            cmd_export_to_workspace,
            cmd_generate_terraform,
            cmd_simulate,
            cmd_workbench_snapshot,
            cmd_restore_version,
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

//! Tauri v2 `#[tauri::command]` IPC handlers (core document, canvas, catalog & export).

use std::sync::Arc;

use p2a_application::{
    AddElementRequest, AutoLayoutRequest, DuplicateElementsRequest, ExportFormat,
};
use p2a_schema::{ArchitectureDocument, LayoutPatch, TopologyPatch};
use prompt2aws_desktop::{ApprovalToken, DesktopIpcBridge, DesktopIpcResponse};
use tauri::State;

pub(crate) struct DesktopAppState {
    pub(crate) bridge: Arc<DesktopIpcBridge>,
}

pub(crate) async fn ipc<F>(
    state: &State<'_, DesktopAppState>,
    f: F,
) -> Result<DesktopIpcResponse, ()>
where
    F: FnOnce(&DesktopIpcBridge) -> DesktopIpcResponse + Send + 'static,
{
    let b = Arc::clone(&state.bridge);
    Ok(
        match tauri::async_runtime::spawn_blocking(move || f(&b)).await {
            Ok(resp) => resp,
            Err(err) => DesktopIpcResponse::err(
                "DESKTOP_JOIN_ERROR",
                format!("blocking desktop task failed: {err}"),
            ),
        },
    )
}

fn parse_export_format(raw: &str) -> Result<ExportFormat, DesktopIpcResponse> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "svg" => Ok(ExportFormat::Svg),
        "png" => Ok(ExportFormat::Png),
        "drawio" => Ok(ExportFormat::Drawio),
        "mermaid" => Ok(ExportFormat::Mermaid),
        other => Err(DesktopIpcResponse::err(
            "INVALID_FORMAT",
            format!("unsupported export format '{other}'; expected svg | png | drawio | mermaid"),
        )),
    }
}

#[tauri::command]
pub(crate) async fn cmd_health(
    state: State<'_, DesktopAppState>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, |b| b.cmd_health()).await
}

#[tauri::command]
pub(crate) async fn cmd_list_documents(
    state: State<'_, DesktopAppState>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, |b| b.cmd_list_documents()).await
}

#[tauri::command]
pub(crate) async fn cmd_get_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_get_document(&document_id)).await
}

#[tauri::command]
pub(crate) async fn cmd_save_document(
    state: State<'_, DesktopAppState>,
    expected_revision: Option<u64>,
    document: ArchitectureDocument,
    summary: String,
    approve_destructive: Option<bool>,
    approval_token: Option<ApprovalToken>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_save_document_with_approval(
            expected_revision,
            &document,
            &summary,
            approve_destructive.unwrap_or(false),
            approval_token.as_ref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_request_delete_approval(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_document_revision: u64,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_request_delete_approval(&document_id, expected_document_revision)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_delete_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_document_revision: u64,
    approval_token: Option<ApprovalToken>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_delete_document(
            &document_id,
            expected_document_revision,
            approval_token.as_ref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_create_from_sample(
    state: State<'_, DesktopAppState>,
    sample_id: String,
    document_id: Option<String>,
    title: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_create_from_sample(&sample_id, document_id, title)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_reset_sample(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_reset_sample(&document_id)).await
}

#[tauri::command]
pub(crate) async fn cmd_save_copy(
    state: State<'_, DesktopAppState>,
    document_id: String,
    title: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.p2a_save_copy(&document_id, title)).await
}

#[tauri::command]
pub(crate) async fn cmd_import_yaml(
    state: State<'_, DesktopAppState>,
    content: String,
    format: Option<String>,
    document_id_override: Option<String>,
    save: Option<bool>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_import_yaml(&content, format, document_id_override, save.unwrap_or(true))
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_import_drawio(
    state: State<'_, DesktopAppState>,
    xml: String,
    document_id: Option<String>,
    page_name: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_import_drawio(&xml, document_id, page_name)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_layout_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
    page_id: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_layout_document(&document_id, page_id.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_apply_layout_patch(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_revision: u64,
    patch: LayoutPatch,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_apply_layout_patch(&document_id, expected_revision, &patch)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_apply_topology_patch(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_revision: u64,
    patch: TopologyPatch,
    approve_destructive: Option<bool>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_apply_topology_patch(
            &document_id,
            expected_revision,
            &patch,
            approve_destructive.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_add_element_atomic(
    state: State<'_, DesktopAppState>,
    document_id: String,
    request: AddElementRequest,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_add_element_atomic(&document_id, &request)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_auto_layout_atomic(
    state: State<'_, DesktopAppState>,
    document_id: String,
    request: AutoLayoutRequest,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_auto_layout_atomic(&document_id, &request)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_duplicate_elements_atomic(
    state: State<'_, DesktopAppState>,
    document_id: String,
    request: DuplicateElementsRequest,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_duplicate_elements_atomic(&document_id, &request)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_list_versions(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_list_versions(&document_id)).await
}

#[tauri::command]
pub(crate) async fn cmd_restore_version(
    state: State<'_, DesktopAppState>,
    document_id: String,
    version_id: String,
    expected_revision: u64,
    approved: bool,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_restore_version(&document_id, &version_id, expected_revision, approved)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_undo_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_document_revision: u64,
    approval_token: Option<ApprovalToken>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_undo_document(
            &document_id,
            expected_document_revision,
            approval_token.as_ref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_redo_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_document_revision: u64,
    approval_token: Option<ApprovalToken>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_redo_document(
            &document_id,
            expected_document_revision,
            approval_token.as_ref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_export_artifact(
    state: State<'_, DesktopAppState>,
    document_id: String,
    format: String,
    page_id: Option<String>,
    theme: Option<String>,
    scale: Option<f32>,
    strict_aws: Option<bool>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_export_artifact(
            &document_id,
            &format,
            page_id,
            theme,
            scale,
            strict_aws.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_export_to_workspace(
    state: State<'_, DesktopAppState>,
    document_id: String,
    format: String,
    out_relative_path: String,
) -> Result<DesktopIpcResponse, ()> {
    let fmt = match parse_export_format(&format) {
        Ok(f) => f,
        Err(r) => return Ok(r),
    };
    ipc(&state, move |b| {
        b.cmd_export_to_workspace(&document_id, fmt, &out_relative_path)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_search_catalog(
    state: State<'_, DesktopAppState>,
    query: String,
    limit: Option<usize>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_search_catalog(&query, limit)).await
}

#[tauri::command]
pub(crate) async fn cmd_get_catalog_metadata(
    state: State<'_, DesktopAppState>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, |b| b.cmd_get_catalog_metadata()).await
}

#[tauri::command]
pub(crate) async fn cmd_get_catalog_icon(
    state: State<'_, DesktopAppState>,
    asset_path: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_get_catalog_icon(&asset_path)).await
}

#[tauri::command]
pub(crate) async fn cmd_sync_catalog(
    state: State<'_, DesktopAppState>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, |b| b.cmd_sync_catalog()).await
}

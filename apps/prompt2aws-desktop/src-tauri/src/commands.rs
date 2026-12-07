//! Tauri v2 `#[tauri::command]` IPC handlers delegating to `DesktopIpcBridge`.

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_application::{AddElementRequest, AutoLayoutRequest, ExportFormat};
use p2a_schema::{ArchitectureDocument, LayoutPatch, TopologyPatch};
use prompt2aws_desktop::{
    ApprovalToken, DesktopAiProposeRequest, DesktopIpcBridge, DesktopIpcResponse,
    DesktopSaveSessionModelRequest,
};
use tauri::State;

pub(crate) struct DesktopAppState {
    pub(crate) bridge: Arc<DesktopIpcBridge>,
}

async fn ipc<F>(state: &State<'_, DesktopAppState>, f: F) -> Result<DesktopIpcResponse, ()>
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
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_save_document(expected_revision, &document, &summary)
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
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_layout_document(&document_id)).await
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
pub(crate) async fn cmd_export_artifact(
    state: State<'_, DesktopAppState>,
    document_id: String,
    format: String,
    page_id: Option<String>,
    theme: Option<String>,
    scale: Option<f32>,
    strict_aws: Option<bool>,
) -> Result<DesktopIpcResponse, ()> {
    let fmt = match parse_export_format(&format) {
        Ok(f) => f,
        Err(r) => return Ok(r),
    };
    ipc(&state, move |b| {
        b.cmd_export_artifact(
            &document_id,
            fmt,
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

#[tauri::command]
pub(crate) async fn cmd_generate_terraform(
    state: State<'_, DesktopAppState>,
    document_id: String,
    format: Option<String>,
    page_id: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_generate_iac(&document_id, format.as_deref(), page_id.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_estimate_pricing(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_estimate_pricing(&document_id)).await
}

#[tauri::command]
pub(crate) async fn cmd_simulate(
    state: State<'_, DesktopAppState>,
    document_id: String,
    page_id: Option<String>,
    seed: Option<u64>,
    initial_requests: Option<u32>,
    max_events: Option<u64>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_simulate_with_options(
            &document_id,
            page_id.as_deref(),
            seed,
            initial_requests,
            max_events,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_workbench_snapshot(
    state: State<'_, DesktopAppState>,
    document_id: String,
    seed: Option<u64>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_workbench_snapshot(&document_id, seed.unwrap_or(42))
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_review_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
    budget: Option<f64>,
    strict: Option<bool>,
    include_not_applicable: Option<bool>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_review_document(
            &document_id,
            budget,
            strict.unwrap_or(false),
            include_not_applicable.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_preview_autofix(
    state: State<'_, DesktopAppState>,
    document_id: String,
    finding_id: String,
    monthly_budget_usd: Option<f64>,
    page_id: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_preview_autofix(
            &document_id,
            &finding_id,
            monthly_budget_usd,
            page_id.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_validate_iac(
    state: State<'_, DesktopAppState>,
    document_id: String,
    files: Option<BTreeMap<String, String>>,
    page_id: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_validate_iac(&document_id, files, page_id.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_compare_drift(
    state: State<'_, DesktopAppState>,
    document_id: String,
    source_kind: String,
    source_id: Option<String>,
    content: String,
    policy: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_compare_drift(
            &document_id,
            &source_kind,
            source_id.as_deref(),
            &content,
            policy.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_list_chat_messages(
    state: State<'_, DesktopAppState>,
    document_id: String,
    limit: Option<usize>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_list_chat_messages(&document_id, limit)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_clear_chat_messages(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_clear_chat_messages(&document_id)).await
}

#[tauri::command]
pub(crate) async fn cmd_list_session_models(
    state: State<'_, DesktopAppState>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, |b| b.cmd_list_session_models()).await
}

#[tauri::command]
pub(crate) async fn cmd_save_session_model(
    state: State<'_, DesktopAppState>,
    request: DesktopSaveSessionModelRequest,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_save_session_model(request)).await
}

#[tauri::command]
pub(crate) async fn cmd_delete_session_model(
    state: State<'_, DesktopAppState>,
    id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_delete_session_model(&id)).await
}

#[tauri::command]
pub(crate) async fn cmd_ai_propose(
    state: State<'_, DesktopAppState>,
    request: DesktopAiProposeRequest,
) -> Result<DesktopIpcResponse, ()> {
    Ok(state.bridge.cmd_ai_propose(request).await)
}

#[tauri::command]
pub(crate) async fn cmd_ai_commit(
    state: State<'_, DesktopAppState>,
    document_id: String,
    proposal_id: String,
    expected_document_revision: u64,
    expected_topology_fingerprint: String,
    approved: bool,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_ai_commit(
            &document_id,
            &proposal_id,
            expected_document_revision,
            &expected_topology_fingerprint,
            approved,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_list_mcp_proposals(
    state: State<'_, DesktopAppState>,
    document_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.p2a_list_mcp_proposals(&document_id)).await
}

#[tauri::command]
pub(crate) async fn cmd_preview_mcp_proposal(
    state: State<'_, DesktopAppState>,
    document_id: String,
    proposal_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.p2a_preview_mcp_proposal(&document_id, &proposal_id)).await
}

#[tauri::command]
pub(crate) async fn cmd_decide_mcp_proposal(
    state: State<'_, DesktopAppState>,
    document_id: String,
    proposal_id: String,
    decision: String,
    expected_document_revision: Option<u64>,
    approval_token: Option<ApprovalToken>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_decide_mcp_proposal(
            &document_id,
            &proposal_id,
            &decision,
            expected_document_revision,
            approval_token,
        )
    })
    .await
}

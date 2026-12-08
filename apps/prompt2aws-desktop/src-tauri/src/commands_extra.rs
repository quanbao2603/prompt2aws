//! Tauri v2 `#[tauri::command]` IPC handlers (workbench, governance, AI, MCP & IaC import).

use std::collections::BTreeMap;

use prompt2aws_desktop::{
    ApprovalToken, DesktopAiProposeRequest, DesktopDriftSyncApplyRequest, DesktopIpcResponse,
    DesktopSaveSessionModelRequest,
};
use tauri::State;

use crate::commands::{ipc, DesktopAppState};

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
pub(crate) async fn cmd_list_workspace_iac_files(
    state: State<'_, DesktopAppState>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, |b| b.cmd_list_workspace_iac_files()).await
}

#[tauri::command]
pub(crate) async fn cmd_compare_drift_path(
    state: State<'_, DesktopAppState>,
    document_id: String,
    rel_path: String,
    source_kind: Option<String>,
    policy: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_compare_drift_path(
            &document_id,
            &rel_path,
            source_kind.as_deref(),
            policy.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_apply_drift_sync(
    state: State<'_, DesktopAppState>,
    document_id: String,
    request: DesktopDriftSyncApplyRequest,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_apply_drift_sync(&document_id, request)).await
}

#[tauri::command]
pub(crate) async fn cmd_import_iac_preview(
    state: State<'_, DesktopAppState>,
    source_kind: String,
    source_id: Option<String>,
    content: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_import_iac_preview(&source_kind, source_id.as_deref(), &content)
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
pub(crate) async fn cmd_get_byok_status(
    state: State<'_, DesktopAppState>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, |b| b.cmd_get_byok_status()).await
}

#[tauri::command]
pub(crate) async fn cmd_set_byok_session(
    state: State<'_, DesktopAppState>,
    provider: String,
    api_key: Option<String>,
    base_url: Option<String>,
    clear_base_url: Option<bool>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        let base_opt = if clear_base_url == Some(true) {
            Some(None)
        } else {
            base_url.as_deref().map(Some)
        };
        b.cmd_set_byok_session(&provider, api_key.as_deref(), base_opt)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_delete_byok_session(
    state: State<'_, DesktopAppState>,
    provider: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| b.cmd_delete_byok_session(&provider)).await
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
    ipc(&state, move |b| {
        b.p2a_preview_mcp_proposal(&document_id, &proposal_id)
    })
    .await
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

#[tauri::command]
pub(crate) async fn cmd_list_workspace_mcp_proposals(
    state: State<'_, DesktopAppState>,
    document_id: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_list_workspace_mcp_proposals(document_id.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_preview_workspace_mcp_proposal(
    state: State<'_, DesktopAppState>,
    proposal_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_preview_workspace_mcp_proposal(&proposal_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_decide_workspace_mcp_proposal(
    state: State<'_, DesktopAppState>,
    proposal_id: String,
    decision: String,
    expected_document_revision: Option<u64>,
    expected_state_revision: Option<u64>,
    approval_token: Option<ApprovalToken>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_decide_workspace_mcp_proposal(
            &proposal_id,
            &decision,
            expected_document_revision,
            expected_state_revision,
            approval_token,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_get_version_diff(
    state: State<'_, DesktopAppState>,
    document_id: String,
    version_id: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.p2a_get_version_diff(&document_id, &version_id)
    })
    .await
}

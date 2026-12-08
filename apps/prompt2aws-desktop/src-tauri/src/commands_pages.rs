//! Tauri v2 `#[tauri::command]` IPC handlers for multi-page CRUD, node reparenting,
//! and whole-document replace preview/commit (`F-R17-09`).

use p2a_application::MoveNodeParentRequest;
use p2a_schema::ArchitectureDocument;
use prompt2aws_desktop::{ApprovalToken, DesktopIpcResponse};
use tauri::State;

use crate::commands::{ipc, DesktopAppState};

#[tauri::command]
pub(crate) async fn cmd_add_page(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_document_revision: u64,
    name: String,
    direction: Option<String>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_add_page(
            &document_id,
            expected_document_revision,
            &name,
            direction.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_rename_page(
    state: State<'_, DesktopAppState>,
    document_id: String,
    page_id: String,
    expected_document_revision: u64,
    name: String,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_rename_page(&document_id, &page_id, expected_document_revision, &name)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_delete_page(
    state: State<'_, DesktopAppState>,
    document_id: String,
    page_id: String,
    expected_document_revision: u64,
    approve_destructive: Option<bool>,
    approved: Option<bool>,
    approval_token: Option<ApprovalToken>,
) -> Result<DesktopIpcResponse, ()> {
    let confirmed = approve_destructive.or(approved).unwrap_or(false);
    ipc(&state, move |b| {
        b.cmd_delete_page(
            &document_id,
            &page_id,
            expected_document_revision,
            confirmed,
            approval_token.as_ref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_move_node_parent_atomic(
    state: State<'_, DesktopAppState>,
    document_id: String,
    request: MoveNodeParentRequest,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_move_node_parent_atomic(&document_id, &request)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_preview_replace_document(
    state: State<'_, DesktopAppState>,
    expected_document_revision: Option<u64>,
    document: ArchitectureDocument,
    issue_approval_token: Option<bool>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_preview_replace_document(
            expected_document_revision,
            &document,
            issue_approval_token.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn cmd_commit_replace_document(
    state: State<'_, DesktopAppState>,
    document_id: String,
    expected_document_revision: Option<u64>,
    document: ArchitectureDocument,
    summary: Option<String>,
    approve_destructive: Option<bool>,
    approval_token: Option<ApprovalToken>,
) -> Result<DesktopIpcResponse, ()> {
    ipc(&state, move |b| {
        b.cmd_commit_replace_document(
            &document_id,
            expected_document_revision,
            &document,
            summary
                .as_deref()
                .unwrap_or("Replaced from desktop canvas"),
            approve_destructive.unwrap_or(false),
            approval_token.as_ref(),
        )
    })
    .await
}

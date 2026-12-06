//! Read-only `/api/v1/documents/{id}/ai/ask` route (`WL-4`).
//!
//! Answers questions about the architecture in Markdown without producing
//! `TopologyPatch` or mutating the document/revision; streams `ai_progress` SSE events.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{
    redact_chat_text, AskArchitectureRequest, MAX_ASK_CONTEXT_BYTES, MAX_ASK_PROMPT_BYTES,
};
use p2a_ports::ApprovalActor;
use serde::{Deserialize, Serialize};

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::routes::{doc_not_found_error, server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{append_chat_records, make_chat_record, next_chat_message_id, ServerState};

#[derive(Debug, Deserialize)]
pub struct AiAskRequestDto {
    pub page_id: Option<String>,
    pub question: String,
    #[serde(default)]
    pub selected_nodes: Vec<String>,
    #[serde(default)]
    pub selected_containers: Vec<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AiAskResponseDto {
    pub api_version: &'static str,
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub answer_markdown: String,
    pub prompt_redactions: usize,
}

/// `POST /api/v1/documents/{id}/ai/ask` — Read-only architecture Q&A (zero document/version mutation).
pub async fn ai_ask_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AiAskRequestDto>,
) -> Result<Json<AiAskResponseDto>, ApiError> {
    if req.question.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_INPUT",
            "question must not be empty",
            false,
        ));
    }
    if req.question.len() > MAX_ASK_PROMPT_BYTES {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INPUT_TOO_LARGE",
            format!("question exceeds maximum {MAX_ASK_PROMPT_BYTES} bytes"),
            false,
        ));
    }

    let services = Arc::clone(&state.services);
    let doc_id = id.clone();
    let doc = tokio::task::spawn_blocking(move || {
        services
            .workspace()
            .open_document(&doc_id)
            .map_err(ApiError::from_app)?
            .ok_or_else(doc_not_found_error)
    })
    .await
    .map_err(server_join_error)??;

    let resolved =
        super::ai::resolve_provider(&state, req.model_profile_id, req.provider, req.model)?;
    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-ask-{now}"));
    let question_redacted = redact_chat_text(&req.question);
    let progress_sink = super::ai::make_progress_sink(&state);
    let cancel_guard = CancelOnDrop::new();

    let resp = state
        .services
        .ask_architecture_question_with_progress(
            resolved.provider.as_ref(),
            &doc,
            &AskArchitectureRequest {
                document_id: id.clone(),
                page_id: req.page_id,
                question: req.question,
                selected_nodes: req.selected_nodes,
                selected_containers: req.selected_containers,
                request_id,
                actor: ApprovalActor::WebUser,
                model_profile_id: None,
                provider: None,
                model: resolved.effective_model,
                max_output_tokens: 2048,
                max_context_bytes: MAX_ASK_CONTEXT_BYTES,
            },
            cancel_guard.flag(),
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    let user_msg = make_chat_record(
        next_chat_message_id()?,
        &id,
        "user",
        question_redacted,
        &resp.request_id,
        Some(&resp.model_id),
        now,
    );
    let asst_msg = make_chat_record(
        next_chat_message_id()?,
        &id,
        "assistant",
        redact_chat_text(&resp.answer_markdown),
        &resp.request_id,
        Some(&resp.model_id),
        unix_now_secs(),
    );
    let services_for_chat = Arc::clone(&state.services);
    tokio::task::spawn_blocking(move || {
        append_chat_records(&services_for_chat, &[user_msg, asst_msg])
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(AiAskResponseDto {
        api_version: API_CONTRACT_VERSION,
        request_id: resp.request_id,
        provider_id: resp.provider_id,
        model_id: resp.model_id,
        answer_markdown: resp.answer_markdown,
        prompt_redactions: resp.prompt_redactions,
    }))
}

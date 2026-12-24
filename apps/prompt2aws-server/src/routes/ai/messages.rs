//! Redacted AI chat history message routes (`GET`/`DELETE /api/v1/documents/{id}/ai/messages`).

use axum::extract::{Path as AxumPath, Query, State};
use axum::Json;
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::server_join_error;
use crate::state::AppFacadeState;

#[derive(Debug, Default, Deserialize)]
pub struct ListAiMessagesQuery {
    pub limit: Option<usize>,
}

pub async fn list_ai_messages_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ListAiMessagesQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let doc_id = id.clone();
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let messages = tokio::task::spawn_blocking(move || {
        services.ai_architect().list_chat_messages(&doc_id, limit)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": id,
        "messages": messages
    })))
}

pub async fn clear_ai_messages_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let doc_id = id.clone();
    let cleared =
        tokio::task::spawn_blocking(move || services.ai_architect().clear_chat_messages(&doc_id))
            .await
            .map_err(server_join_error)?
            .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": id,
        "cleared": cleared
    })))
}

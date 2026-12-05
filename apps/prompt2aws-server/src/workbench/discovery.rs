//! Read-only cloud/MiniStack/mock discovery preview route (`requires_approval: true`).

use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use p2a_ports::{CloudDiscoveryTargetRequest, DiscoveryRequest};

use crate::dto::{ApiError, DiscoveryPreviewRequestDto, API_CONTRACT_VERSION};
use crate::routes::{server_join_error, CancelOnDrop};
use crate::state::ServerState;

/// `POST /api/v1/discovery/preview` — Read-only cloud/MiniStack/mock discovery preview (`requires_approval: true`).
pub async fn discovery_preview_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<DiscoveryPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let target = req.target.unwrap_or_else(|| "mock".to_string());
    let region = req.region.unwrap_or_else(|| "us-east-1".to_string());
    let doc_id = req
        .document_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("discovered_{}", region.replace('-', "_")));

    let existing_doc = if let Some(merge_id) = req.merge_into_document_id {
        let services = Arc::clone(&state.services);
        tokio::task::spawn_blocking(move || services.workspace().open_document(&merge_id))
            .await
            .map_err(server_join_error)?
            .map_err(ApiError::from_app)?
    } else {
        None
    };

    let target_req = CloudDiscoveryTargetRequest::new(target, region.clone());
    let cancel_guard = CancelOnDrop::new();
    let preview = state
        .services
        .discover_cloud_preview(
            &target_req,
            DiscoveryRequest {
                region,
                ..Default::default()
            },
            existing_doc.as_ref(),
            &doc_id,
            cancel_guard.flag(),
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "provenance": preview.provenance,
        "merge_summary": preview.merge_summary,
        "unknown_resource_ids": preview.unknown_resource_ids,
        "partial_failures": preview.partial_failures,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "layout_preview": preview.layout_preview,
        "requires_approval": preview.requires_approval
    })))
}

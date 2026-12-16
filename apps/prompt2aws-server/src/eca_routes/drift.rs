//! Offline HCL validation & uploaded/pasted drift comparison handlers (`W-P0-5`, `S2-7` #9).

use std::collections::BTreeMap;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use p2a_ai::summarize_topology_patch;
use p2a_application::{
    ApplicationError, IacTargetFormat, RenderArchitectureRequest, WebDriftCompareRequest,
};
use p2a_ports::ApprovalActor;
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyPatch};
use serde::Deserialize;

use crate::dto::{ApiError, DriftCompareRequestDto, IacValidateRequestDto, API_CONTRACT_VERSION};
use crate::routes::{server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, ServerState};

#[derive(Debug, Deserialize)]
pub struct DriftPreviewDiagramRequestDto {
    pub topology_patch: TopologyPatch,
}

/// Mountable `/documents/{id}/drift/*` ECA routes (`W-P0-5`, `W-P2-3`, `S4-1`).
pub fn drift_routes() -> Router<ServerState> {
    Router::new()
        .route("/documents/{id}/drift/compare", post(drift_compare_handler))
        .route(
            "/documents/{id}/drift/preview-diagram",
            post(preview_drift_diagram_handler),
        )
}

/// `POST /api/v1/documents/{id}/iac/validate` — Pure offline HCL static & security validator.
pub async fn validate_document_iac_handler(
    State(app): State<AppFacadeState>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<IacValidateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let payload = tokio::task::spawn_blocking(move || {
        let files: BTreeMap<String, String> = if let Some(supplied) = req.files {
            supplied
        } else {
            let Some(doc) = services
                .document_queries()
                .get_document(&doc_id)
                .map_err(ApiError::from_app)?
            else {
                return Err(ApiError::new(
                    StatusCode::NOT_FOUND,
                    "DOC_NOT_FOUND",
                    format!("document '{doc_id}' not found"),
                    false,
                ));
            };
            let bundle = services
                .governance_drift()
                .generate_iac_bundle(
                    &doc,
                    req.page_id.as_deref(),
                    IacTargetFormat::Terraform,
                    Default::default(),
                )
                .map_err(ApiError::from_app)?;
            bundle.files
        };

        let files_count = files.len();
        let report = services.governance_drift().validate_hcl_offline(&files);
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "document_id": doc_id,
            "files_validated": files_count,
            "report": report
        }))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

/// `POST /api/v1/documents/{id}/drift/compare` — Compare diagram against pasted/uploaded IaC
/// and create an approval-gated `drift_sync_proposal` paired with a one-time HMAC `ApprovalToken` (`W-P0-5`).
pub async fn drift_compare_handler(
    State(app): State<AppFacadeState>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftCompareRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
        let source_id = req
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "uploaded-iac".to_string());
        let outcome = services
            .governance_drift()
            .create_web_drift_comparison_proposal(&WebDriftCompareRequest {
                document_id: doc_id,
                source_kind: req.source_kind,
                source_id,
                content: req.content,
                policy: req.policy,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                include_preview_diagram: false,
            })
            .map_err(ApiError::from_app)?;

        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "proposal_id": outcome.proposal_id,
            "document_id": outcome.document_id,
            "document_revision": outcome.document_revision,
            "base_topology_fingerprint": outcome.base_topology_fingerprint,
            "requires_approval": outcome.requires_approval,
            "approval_token": outcome.approval_token,
            "comparison": outcome.comparison
        }))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

/// `POST /api/v1/documents/{id}/drift/preview-diagram` — Non-mutating on-canvas visual preview
/// for `iac_to_diagram` drift proposals (`W-P2-3`).
pub async fn preview_drift_diagram_handler(
    State(app): State<AppFacadeState>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftPreviewDiagramRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let payload = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .document_queries()
            .get_document(&doc_id)
            .map_err(ApiError::from_app)?
        else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                format!("document '{doc_id}' not found"),
                false,
            ));
        };
        let page_id = req.topology_patch.target_page_id.clone();
        let diff = doc
            .pages
            .iter()
            .find(|p| p.id == page_id)
            .map(|page| summarize_topology_patch(page, &req.topology_patch));
        let proposed_doc = match apply_topology_patch(&doc, &req.topology_patch)
            .map_err(|e| ApiError::from_app(ApplicationError::Schema(e)))?
        {
            PatchApplyOutcome::Applied { document, .. } => *document,
            PatchApplyOutcome::Conflict { conflict } => {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "PATCH_CONFLICT",
                    conflict.message,
                    false,
                ));
            }
        };
        let rendered = services
            .render_export()
            .render_architecture(
                &proposed_doc,
                &RenderArchitectureRequest {
                    page_id: Some(page_id),
                    ..Default::default()
                },
                cancel.as_ref(),
            )
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "document_id": doc_id,
            "proposed_document": proposed_doc,
            "page_layouts": rendered.layouts,
            "validation": rendered.validation,
            "diff": diff,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}

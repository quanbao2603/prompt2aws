//! Workspace-bounded drift listing, compare-path, and approval-gated sync-apply routes (`WL-5` / 5C).
//!
//! Zero business rules or direct FS/SQL in handlers: every call delegates strictly to
//! `Arc<AppServices>` inside `tokio::task::spawn_blocking`.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{DriftComparePathRequest, DriftSyncApplyRequest, DriftSyncDirection};
use p2a_ports::{ApprovalActor, ApprovalToken};
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::ServerState;

#[derive(Debug, Deserialize)]
pub struct DriftComparePathRequestDto {
    #[serde(alias = "relative_path")]
    pub rel_path: String,
    #[serde(default)]
    pub source_kind: Option<String>,
    #[serde(default)]
    pub policy: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DriftSyncApplyRequestDto {
    pub direction: DriftSyncDirection,
    pub proposal_id: String,
    pub expected_document_revision: u64,
    pub base_topology_fingerprint: String,
    pub approval_token: ApprovalToken,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub target_rel_path: Option<String>,
}

/// `GET /api/v1/workspace/iac-files` — Lists allowlisted IaC files inside the workspace root.
pub async fn list_workspace_iac_files_handler(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let files = tokio::task::spawn_blocking(move || services.list_workspace_iac_files())
        .await
        .map_err(server_join_error)?
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "files": files
    })))
}

/// `POST /api/v1/documents/{id}/drift/compare-path` — Reads a bounded workspace IaC file and
/// creates an approval-gated `drift_sync_proposal` paired with a signed `ApprovalToken`.
pub async fn drift_compare_path_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftComparePathRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let nonce = generate_random_nonce().map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY_RNG_ERROR",
            err,
            false,
        )
    })?;
    let outcome = tokio::task::spawn_blocking(move || {
        services
            .compare_drift_from_workspace_path(&DriftComparePathRequest {
                document_id: doc_id,
                rel_path: req.rel_path,
                source_kind: req.source_kind,
                policy: req.policy,
                actor: ApprovalActor::WebUser,
                nonce,
                now_epoch_secs: now,
            })
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposal_id": outcome.proposal_id,
        "document_id": outcome.document_id,
        "document_revision": outcome.document_revision,
        "base_topology_fingerprint": outcome.base_topology_fingerprint,
        "source_rel_path": outcome.source_rel_path,
        "source_kind": outcome.source_kind,
        "source_fingerprint": outcome.source_fingerprint,
        "requires_approval": outcome.requires_approval,
        "approval_token": outcome.approval_token,
        "comparison": outcome.comparison
    })))
}

/// `POST /api/v1/documents/{id}/drift/sync-apply` — Verifies one-time HMAC `ApprovalToken` + CAS
/// and applies approved drift sync (`iac_to_diagram` or `diagram_to_iac`).
pub async fn drift_sync_apply_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftSyncApplyRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-drift-{now}"));
    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = services
            .apply_drift_sync(&DriftSyncApplyRequest {
                document_id: doc_id,
                direction: req.direction,
                proposal_id: req.proposal_id,
                expected_document_revision: req.expected_document_revision,
                base_topology_fingerprint: req.base_topology_fingerprint,
                approval_token: req.approval_token,
                actor: ApprovalActor::WebUser,
                request_id,
                target_rel_path: req.target_rel_path,
                now_epoch_secs: now,
            })
            .map_err(ApiError::from_app)?;
        if outcome.committed_document.is_some() {
            state_blocking
                .record_internal_doc_revision(&outcome.document_id, outcome.document_revision);
        }
        Ok::<_, ApiError>(outcome)
    })
    .await
    .map_err(server_join_error)??;

    if outcome.committed_document.is_some() {
        state.emit_event(
            "topology_updated",
            serde_json::json!({
                "document_id": outcome.document_id,
                "revision": outcome.document_revision,
                "topology_fingerprint": outcome.topology_fingerprint
            }),
        );
    }

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "outcome": outcome
    })))
}

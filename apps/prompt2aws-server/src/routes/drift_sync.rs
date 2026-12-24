//! Workspace-bounded drift listing, compare-path, and approval-gated sync-apply routes (`WL-5` / 5C).
//!
//! Zero business rules or direct FS/SQL in handlers: every call delegates strictly to
//! `Arc<AppServices>` inside `tokio::task::spawn_blocking`.

use axum::extract::{Path as AxumPath, Query as AxumQuery, State};
use axum::Json;
use p2a_application::{
    ArchitectureSourceKind, CloudDriftCompareRequest, DriftComparePathRequest,
    DriftSyncApplyRequest, DriftSyncDirection,
};
use p2a_ports::{ApprovalActor, ApprovalToken, DiscoveryRequest, MAX_IAC_FILE_BYTES};
use serde::Deserialize;

use crate::dto::{ApiError, DiscoveryPreviewRequestDto, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, SseEventHub};
use crate::workbench::resolve_discovery_target;

#[derive(Debug, Deserialize)]
pub struct WorkspaceIacContentQuery {
    #[serde(alias = "relative_path")]
    pub rel_path: String,
}

#[derive(Debug, Deserialize)]
pub struct DriftComparePathRequestDto {
    #[serde(alias = "relative_path")]
    pub rel_path: String,
    #[serde(default)]
    pub source_kind: Option<String>,
    #[serde(default)]
    pub policy: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DriftCompareCloudRequestDto {
    #[serde(flatten)]
    pub discovery: DiscoveryPreviewRequestDto,
    #[serde(default)]
    pub policy: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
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

fn infer_workspace_iac_source_kind(rel_path: &str, content: &str) -> &'static str {
    let lower = rel_path.trim().to_ascii_lowercase();
    if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "cloudformation"
    } else if lower.ends_with(".json") {
        if content.contains("\"AWSTemplateFormatVersion\"") {
            "cloudformation"
        } else {
            "tfjson"
        }
    } else {
        "terraform"
    }
}

/// `GET /api/v1/workspace/iac-files/content?rel_path=...` — Strictly read-only bounded read of one
/// allowlisted workspace IaC file (redacted) so the Drift editor stays synced with File Compare.
pub async fn read_workspace_iac_file_handler(
    State(app): State<AppFacadeState>,
    AxumQuery(query): AxumQuery<WorkspaceIacContentQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let rel_path = query.rel_path;
    let rel_for_read = rel_path.clone();
    let content = tokio::task::spawn_blocking(move || {
        services
            .governance_drift()
            .read_workspace_iac_file(&rel_for_read, MAX_IAC_FILE_BYTES)
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(server_join_error)??;
    let source_kind = infer_workspace_iac_source_kind(&rel_path, &content);
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "rel_path": rel_path,
        "source_kind": source_kind,
        "content": content
    })))
}

/// `GET /api/v1/workspace/iac-files` — Lists allowlisted IaC files inside the workspace root.
pub async fn list_workspace_iac_files_handler(
    State(app): State<AppFacadeState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let files =
        tokio::task::spawn_blocking(move || services.governance_drift().list_workspace_iac_files())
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
    State(app): State<AppFacadeState>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftComparePathRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let now = unix_now_secs();
    let nonce = services
        .auth_model()
        .random_nonce_hex()
        .map_err(ApiError::from_app)?;
    let outcome = tokio::task::spawn_blocking(move || {
        services
            .governance_drift()
            .compare_drift_from_workspace_path(&DriftComparePathRequest {
                document_id: doc_id,
                rel_path: req.rel_path,
                source_kind: req.source_kind,
                policy: req.policy,
                actor: ApprovalActor::WebUser,
                nonce,
                now_epoch_secs: now,
                page_id: req.page_id,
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
        "source_content": outcome.source_content,
        "diagram_to_iac_target_files": outcome.diagram_to_iac_target_files,
        "comparison": outcome.comparison
    })))
}

/// `POST /api/v1/documents/{id}/drift/compare-cloud` — Runs read-only AWS/MiniStack/Mock discovery
/// and compares it against the document as an `iac_to_diagram`-locked drift proposal.
pub async fn drift_compare_cloud_handler(
    State(app): State<AppFacadeState>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftCompareCloudRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (target_req, region, requested_services) = resolve_discovery_target(&app, &req.discovery)?;
    let is_aws_live = target_req.target == "aws-live";
    let source_kind = if is_aws_live {
        ArchitectureSourceKind::AwsAccount
    } else {
        ArchitectureSourceKind::MiniStack
    };
    let source_id = format!("{}:{}:{}", target_req.target, region, doc_id);
    let discovery_doc_id = format!("cloud_drift_{}", region.replace('-', "_"));

    let cancel_guard = CancelOnDrop::new();
    let preview = app
        .cloud_pricing()
        .discover_cloud_preview(
            &target_req,
            DiscoveryRequest {
                region,
                requested_services,
                ..Default::default()
            },
            None,
            &discovery_doc_id,
            cancel_guard.flag(),
        )
        .await
        .map_err(ApiError::from_app)?;
    let discovered_doc = preview.proposed_document;
    let discovery_provenance = preview.provenance;
    let partial_failures = preview.partial_failures;

    let services = app.services_arc();
    let now = unix_now_secs();
    let doc_id_for_task = doc_id.clone();
    let policy = req.policy;
    let page_id = req.page_id;
    let outcome = tokio::task::spawn_blocking(move || {
        services
            .governance_drift()
            .compare_drift_with_discovered_cloud(&CloudDriftCompareRequest {
                document_id: doc_id_for_task,
                source_kind,
                source_id,
                discovered_doc,
                policy,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                page_id,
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
        "source_kind": outcome.source_kind,
        "source_id": outcome.source_id,
        "requires_approval": outcome.requires_approval,
        "approval_token": outcome.approval_token,
        "diagram_to_iac_target_files": outcome.diagram_to_iac_target_files,
        "comparison": outcome.comparison,
        "discovery_provenance": discovery_provenance,
        "partial_failures": partial_failures
    })))
}

/// `POST /api/v1/documents/{id}/drift/sync-apply` — Verifies one-time HMAC `ApprovalToken` + CAS
/// and applies approved drift sync (`iac_to_diagram` or `diagram_to_iac`).
pub async fn drift_sync_apply_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftSyncApplyRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-drift-{now}"));
    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = services
            .governance_drift()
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
            sse_blocking
                .record_internal_doc_revision(&outcome.document_id, outcome.document_revision);
        }
        Ok::<_, ApiError>(outcome)
    })
    .await
    .map_err(server_join_error)??;

    if outcome.committed_document.is_some() {
        sse_hub.emit_event(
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

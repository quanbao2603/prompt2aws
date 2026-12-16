//! Read-only cloud/MiniStack/mock discovery targets & preview routes (`requires_approval: true`).

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use p2a_application::app_services::canonicalize_discovery_target;
use p2a_ports::cloud::is_valid_aws_profile_name;
use p2a_ports::{CloudDiscoveryTargetRequest, DiscoveryRequest};

use crate::dto::{
    ApiError, DiscoveryPreviewRequestDto, DiscoveryTargetDto, DiscoveryTargetsResponseDto,
    API_CONTRACT_VERSION,
};
use crate::routes::{server_join_error, CancelOnDrop};
use crate::state::AppFacadeState;

/// `GET /api/v1/discovery/targets` — Lists discovery targets and redacted AWS profile names.
pub async fn discovery_targets_handler(
    State(app): State<AppFacadeState>,
) -> Result<Json<DiscoveryTargetsResponseDto>, ApiError> {
    let services = app.services_arc();
    let (targets, profiles) = tokio::task::spawn_blocking(move || {
        let targets: Vec<DiscoveryTargetDto> = services
            .cloud_pricing()
            .discovery_targets()
            .into_iter()
            .map(Into::into)
            .collect();
        (targets, services.cloud_pricing().list_aws_profiles())
    })
    .await
    .map_err(server_join_error)?;
    Ok(Json(DiscoveryTargetsResponseDto {
        api_version: API_CONTRACT_VERSION.to_string(),
        targets,
        aws_profiles: profiles.names,
        credential_source: profiles.source,
        redacted_status: profiles.redacted_status,
    }))
}

/// `POST /api/v1/discovery/preview` — Read-only cloud/MiniStack/mock discovery preview (`requires_approval: true`).
pub async fn discovery_preview_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<DiscoveryPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let target = canonicalize_discovery_target(req.target.as_deref())
        .map_err(ApiError::from_app)?
        .to_string();
    if let Some(ref p) = req.profile {
        if !is_valid_aws_profile_name(p) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_PROFILE",
                "invalid AWS profile name; expected [A-Za-z0-9_.-]{1,64} without '..'",
                false,
            ));
        }
    }
    let ministack_endpoint = req
        .ministack_endpoint
        .as_deref()
        .map(|raw| app.cloud_pricing().validate_loopback_http_endpoint(raw))
        .transpose()
        .map_err(ApiError::from_app)?;

    if target == "aws-live" {
        if let Some(info) = app
            .cloud_pricing()
            .discovery_targets()
            .into_iter()
            .find(|t| t.target == "aws-live" && !t.available)
        {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "NOT_CONFIGURED",
                info.unavailable_reason
                    .unwrap_or_else(|| "aws-live requires `--features aws-live`".to_string()),
                false,
            ));
        }
    }

    let region = req
        .region
        .filter(|r| !r.trim().is_empty())
        .unwrap_or_else(|| "us-east-1".to_string());
    let doc_id = req
        .document_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("discovered_{}", region.replace('-', "_")));
    let existing_doc = match req.merge_into_document_id {
        Some(merge_id) => {
            let services = app.services_arc();
            tokio::task::spawn_blocking(move || services.document_queries().get_document(&merge_id))
                .await
                .map_err(server_join_error)?
                .map_err(ApiError::from_app)?
        }
        None => None,
    };

    let target_req = CloudDiscoveryTargetRequest {
        target,
        region: region.clone(),
        profile: req.profile,
        ministack_endpoint,
    };
    let cancel_guard = CancelOnDrop::new();
    let preview = app
        .cloud_pricing()
        .discover_cloud_preview(
            &target_req,
            DiscoveryRequest {
                region,
                requested_services: req.requested_services.unwrap_or_default(),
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
        "scan_id": preview.provenance.scan_id,
        "truncated_at_limit": preview.provenance.truncated_at_limit,
        "capabilities_snapshot": preview.provenance.capabilities_snapshot,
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

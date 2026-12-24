//! Read-only cloud/MiniStack/mock discovery targets & preview routes (`requires_approval: true`).

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use p2a_application::app_services::canonicalize_discovery_target;
use p2a_ports::cloud::is_valid_aws_profile_name;
use p2a_ports::{
    validate_aws_region_slug, CloudDiscoveryTargetRequest, DiscoveryRequest,
    EphemeralAwsCredentials, SecretString,
};

use crate::dto::{
    ApiError, DiscoveryPreviewRequestDto, DiscoveryTargetDto, DiscoveryTargetsResponseDto,
    MinistackHealthRequestDto, API_CONTRACT_VERSION,
};
use crate::runtime_support::{server_join_error, CancelOnDrop};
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
        aws_sso_available: app.cloud_pricing().has_aws_sso(),
    }))
}

/// Validates and canonicalizes a cloud/MiniStack/mock discovery target request without performing network I/O.
pub(crate) fn resolve_discovery_target(
    app: &AppFacadeState,
    req: &DiscoveryPreviewRequestDto,
) -> Result<(CloudDiscoveryTargetRequest, String, Vec<String>), ApiError> {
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

    let ephemeral_credentials = resolve_ephemeral_credentials(app, req)?;
    let profile = if ephemeral_credentials.is_some() {
        None
    } else {
        req.profile.clone()
    };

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

    let raw_region = req
        .region
        .clone()
        .filter(|r| !r.trim().is_empty())
        .unwrap_or_else(|| "us-east-1".to_string());
    let region = if target == "aws-live" {
        validate_aws_region_slug(&raw_region)
            .map_err(|e| ApiError::from_app(p2a_application::ApplicationError::Port(e)))?
    } else {
        raw_region
    };
    let requested_services = req.requested_services.clone().unwrap_or_default();
    let target_req = CloudDiscoveryTargetRequest {
        target,
        region: region.clone(),
        profile,
        ministack_endpoint,
        ephemeral_credentials,
    };
    Ok((target_req, region, requested_services))
}

/// `POST /api/v1/discovery/preview` — Read-only cloud/MiniStack/mock discovery preview (`requires_approval: true`).
pub async fn discovery_preview_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<DiscoveryPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (target_req, region, requested_services) = resolve_discovery_target(&app, &req)?;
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

    let cancel_guard = CancelOnDrop::new();
    let preview = app
        .cloud_pricing()
        .discover_cloud_preview_with_options(
            &target_req,
            DiscoveryRequest {
                region,
                requested_services,
                ..Default::default()
            },
            p2a_application::cloud_service::DiscoverPreviewOptions {
                existing_doc: existing_doc.as_ref(),
                merge_page_id: req.merge_page_id.as_deref(),
                document_id: &doc_id,
                document_title: req.document_title.as_deref(),
            },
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

/// `POST /api/v1/discovery/test-ministack` — Probes a loopback MiniStack/LocalStack endpoint.
pub async fn test_ministack_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<MinistackHealthRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cancel_guard = CancelOnDrop::new();
    let report = app
        .cloud_pricing()
        .probe_ministack_endpoint(&req.endpoint, cancel_guard.flag())
        .await
        .map_err(ApiError::from_app)?;
    let mut val = serde_json::to_value(report).map_err(|e| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERIALIZATION_ERROR",
            e.to_string(),
            false,
        )
    })?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "api_version".to_string(),
            serde_json::Value::String(API_CONTRACT_VERSION.to_string()),
        );
    }
    Ok(Json(val))
}

fn validate_credential_part(raw: &str, field: &str, max_len: usize) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_CREDENTIALS",
            format!("AWS credential field '{field}' cannot be empty"),
            false,
        ));
    }
    if trimmed.len() > max_len || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f || b == b' ') {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_CREDENTIALS",
            format!("AWS credential field '{field}' contains invalid characters or exceeds limit"),
            false,
        ));
    }
    Ok(trimmed.to_string())
}

fn resolve_ephemeral_credentials(
    app: &AppFacadeState,
    req: &DiscoveryPreviewRequestDto,
) -> Result<Option<EphemeralAwsCredentials>, ApiError> {
    if let Some(sid) = req
        .aws_session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return app
            .cloud_pricing()
            .resolve_aws_sso_credentials(sid)
            .map(Some)
            .map_err(ApiError::from_app);
    }
    let ak = req.access_key_id.as_deref().map(str::trim).unwrap_or("");
    let sk = req
        .secret_access_key
        .as_deref()
        .map(str::trim)
        .unwrap_or("");
    let st = req.session_token.as_deref().map(str::trim).unwrap_or("");
    if ak.is_empty() && sk.is_empty() && st.is_empty() {
        return Ok(None);
    }
    if ak.is_empty() || sk.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_CREDENTIALS",
            "both Access Key ID and Secret Access Key are required",
            false,
        ));
    }
    let access_key_id = validate_credential_part(ak, "access_key_id", 256)?;
    let secret_access_key = validate_credential_part(sk, "secret_access_key", 4096)?;
    let session_token = if st.is_empty() {
        None
    } else {
        Some(SecretString::new(validate_credential_part(
            st,
            "session_token",
            4096,
        )?))
    };
    Ok(Some(EphemeralAwsCredentials {
        access_key_id,
        secret_access_key: SecretString::new(secret_access_key),
        session_token,
    }))
}

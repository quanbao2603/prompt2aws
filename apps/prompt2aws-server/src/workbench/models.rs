//! RAM-only session BYOK and custom AI model profile management + connectivity probe routes.

use axum::extract::{Path as AxumPath, State};
use axum::Json;
use p2a_application::{ProbeModelRequest, SaveModelProfileRequest};

use crate::dto::{
    ApiError, SaveSessionModelRequestDto, SessionByokRequestDto, SessionByokTestRequestDto,
    SessionModelProfileDto, SessionModelTestRequestDto, API_CONTRACT_VERSION,
};
use crate::runtime_support::{server_join_error, unix_now_millis, CancelOnDrop};
use crate::state::AppFacadeState;

/// `GET /api/v1/session/byok` — Returns ONLY boolean provider readiness & optional non-secret base URL.
pub async fn get_byok_status_handler(
    State(app): State<AppFacadeState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let status = tokio::task::spawn_blocking(move || services.auth_model().byok_status())
        .await
        .map_err(server_join_error)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "providers": status.providers,
        "openai_compatible_base_url": status.openai_compatible_base_url,
        "storage_mode": status.storage_mode,
        "session_storage_mode": status.session_storage_mode,
        "sources": status.sources
    })))
}

/// `POST /api/v1/session/byok` — Stores or clears a volatile RAM-only BYOK key (and optional base URL)
/// for this server session.
pub async fn set_byok_session_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<SessionByokRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let status = tokio::task::spawn_blocking(move || {
        let base_url_opt = req.base_url.as_ref().map(|opt| opt.as_deref());
        services
            .auth_model()
            .upsert_byok_key(&req.provider, req.api_key.as_deref(), base_url_opt)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "providers": status.providers,
        "openai_compatible_base_url": status.openai_compatible_base_url,
        "storage_mode": status.storage_mode,
        "session_storage_mode": status.session_storage_mode,
        "sources": status.sources
    })))
}

/// `DELETE /api/v1/session/byok/{provider}` — Clears a volatile RAM-only BYOK key (and
/// `openai_compatible` base URL) immediately without touching OS Keyring.
pub async fn delete_byok_session_handler(
    State(app): State<AppFacadeState>,
    AxumPath(provider): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let deleted_provider = provider.trim().to_ascii_lowercase();
    let status =
        tokio::task::spawn_blocking(move || services.auth_model().delete_byok_key(&provider))
            .await
            .map_err(server_join_error)?
            .map_err(ApiError::from_app)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "deleted_provider": deleted_provider,
        "providers": status.providers,
        "openai_compatible_base_url": status.openai_compatible_base_url,
        "storage_mode": status.storage_mode,
        "session_storage_mode": status.session_storage_mode,
        "sources": status.sources
    })))
}

/// `POST /api/v1/session/byok/test` — Runs a bounded, redacted connectivity probe against the
/// selected AI provider (`mock | ollama | openai | gemini | bedrock | openai_compatible`).
pub async fn test_byok_session_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<SessionByokTestRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cancel_guard = CancelOnDrop::new();
    let probe = app
        .ai_architect()
        .probe_model(
            ProbeModelRequest {
                profile_id: None,
                protocol_or_provider: req.provider,
                model_id: req.model,
                base_url: None,
                aws_region: None,
                inline_api_key: None,
                use_session_byok_fallback: true,
                reasoning_effort: None,
            },
            cancel_guard.flag(),
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "provider": probe.provider,
        "ok": probe.ok,
        "status": probe.status,
        "message": probe.message,
        "latency_ms": probe.latency_ms
    })))
}

/// `GET /api/v1/session/models` — Lists persistent custom AI model profiles (NEVER returns API keys).
pub async fn list_session_models_handler(
    State(app): State<AppFacadeState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let models: Vec<SessionModelProfileDto> = tokio::task::spawn_blocking(move || {
        services
            .auth_model()
            .list_profiles()
            .unwrap_or_default()
            .into_iter()
            .map(Into::into)
            .collect()
    })
    .await
    .map_err(server_join_error)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "models": models
    })))
}

/// `POST /api/v1/session/models` — Validates, normalizes, and upserts a persistent custom AI model profile.
pub async fn save_session_model_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<SaveSessionModelRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let now_ms = unix_now_millis();
    let (model, models) = tokio::task::spawn_blocking(move || {
        services.auth_model().save_profile(
            SaveModelProfileRequest {
                id: req.id,
                provider_preset: req.provider_preset,
                protocol: req.protocol,
                model_id: req.model_id,
                api_key: req.api_key,
                clear_api_key: req.clear_api_key.unwrap_or(false),
                base_url: req.base_url,
                reasoning_effort: req.reasoning_effort,
                max_output_tokens: req.max_output_tokens,
            },
            now_ms,
        )
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let model_dto: SessionModelProfileDto = model.into();
    let models_dto: Vec<SessionModelProfileDto> = models.into_iter().map(Into::into).collect();
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "model": model_dto,
        "models": models_dto
    })))
}

/// `DELETE /api/v1/session/models/{id}` — Deletes a custom model profile AND wipes its stored secret.
pub async fn delete_session_model_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let delete_id = id.clone();
    let models: Vec<SessionModelProfileDto> = tokio::task::spawn_blocking(move || {
        services
            .auth_model()
            .delete_profile(&delete_id)
            .map(|items| items.into_iter().map(Into::into).collect())
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "deleted_id": id,
        "models": models
    })))
}

/// `POST /api/v1/session/models/test` — Runs a bounded, redacted connectivity test using either
/// inline unsaved credentials or a saved `profile_id`'s RAM secret without mutating stored profiles.
pub async fn test_session_model_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<SessionModelTestRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cancel_guard = CancelOnDrop::new();
    let probe = app
        .ai_architect()
        .probe_model(
            ProbeModelRequest {
                profile_id: req.profile_id,
                protocol_or_provider: req.protocol,
                model_id: req.model_id,
                base_url: req.base_url,
                aws_region: None,
                inline_api_key: req.api_key,
                use_session_byok_fallback: false,
                reasoning_effort: req.reasoning_effort,
            },
            cancel_guard.flag(),
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "provider": probe.provider,
        "ok": probe.ok,
        "status": probe.status,
        "message": probe.message,
        "latency_ms": probe.latency_ms
    })))
}

//! Shared HTTP route runtime helpers: cancellation guard, timestamps, body limits, error mapping,
//! and AI progress/provider helpers decoupled from route modules.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use p2a_ai::{AiProgressEvent, FnProgressSink};
use p2a_application::{ResolveAiProviderRequest, ResolvedAiProvider};
use p2a_ports::AtomicCancelFlag;

use crate::dto::ApiError;
use crate::state::{AppFacadeState, SseEventHub};

/// Default `/api/v1` request body limit (`4 MiB`).
pub(crate) const DEFAULT_API_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// Expanded body ceiling strictly for Vision-capable AI endpoints (~4 MiB raw image => ~5.6 MB base64 + JSON).
pub(crate) const AI_VISION_MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// RAII request-drop cancellation guard (`P1-6`, `P2-2`): sets the pure `AtomicCancelFlag`
/// as soon as Axum drops an in-flight HTTP handler future (e.g., client disconnect).
pub(crate) struct CancelOnDrop(Arc<AtomicCancelFlag>);

impl CancelOnDrop {
    pub(crate) fn new() -> Self {
        Self(Arc::new(AtomicCancelFlag::new()))
    }

    pub(crate) fn flag(&self) -> &AtomicCancelFlag {
        self.0.as_ref()
    }

    pub(crate) fn arc(&self) -> Arc<AtomicCancelFlag> {
        Arc::clone(&self.0)
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(crate) fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn unix_now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

pub(crate) fn server_join_error(err: tokio::task::JoinError) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "SERVER_JOIN",
        err.to_string(),
        false,
    )
}

pub(crate) fn doc_not_found_error() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "DOC_NOT_FOUND",
        "document not found",
        false,
    )
}

pub(crate) fn make_progress_sink(
    sse_hub: &SseEventHub,
) -> FnProgressSink<impl Fn(AiProgressEvent) + Send + Sync> {
    let hub = sse_hub.clone();
    FnProgressSink(move |ev| {
        if let Ok(payload) = serde_json::to_value(ev) {
            hub.emit_event("ai_progress", payload);
        }
    })
}

pub(crate) fn resolve_provider(
    app: &AppFacadeState,
    model_profile_id: Option<String>,
    provider: Option<String>,
    model: Option<String>,
) -> Result<ResolvedAiProvider, ApiError> {
    app.ai_architect()
        .resolve_provider(ResolveAiProviderRequest {
            model_profile_id,
            provider,
            model,
            ..Default::default()
        })
        .map_err(ApiError::from_app)
}

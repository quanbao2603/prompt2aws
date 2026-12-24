//! Read-only `/api/v1/ai/distill-spec` route (`Wave U8 / P1-5`).
//!
//! Condenses raw Vietnamese/English PRDs into a concise 6-section Markdown Architecture Brief
//! without creating or mutating documents, revisions, or chat history; streams `ai_progress` SSE events.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use p2a_ai::{ai_error_codes, DistillMode, DISTILL_DEFAULT_MAX_OUTPUT_TOKENS};
use p2a_application::DistillSpecRequest;
use p2a_ports::ApprovalActor;
use serde::{Deserialize, Serialize};

use super::long_spec::enforce_prompt_admission;
use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, SseEventHub};

#[derive(Debug, Default, Deserialize)]
pub struct AiDistillSpecRequestDto {
    pub prompt: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AiDistillSpecResponseDto {
    pub api_version: &'static str,
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub brief_markdown: String,
    pub input_chars: usize,
    pub output_chars: usize,
    pub detected_services: Vec<String>,
    pub prompt_redactions: usize,
    pub mode: DistillMode,
}

/// `POST /api/v1/ai/distill-spec` — Read-only specification distillation (zero document/chat mutations).
pub async fn ai_distill_spec_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    Json(req): Json<AiDistillSpecRequestDto>,
) -> Result<Json<AiDistillSpecResponseDto>, ApiError> {
    if req.prompt.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            ai_error_codes::EMPTY_PROMPT,
            "prompt must not be empty",
            false,
        ));
    }
    enforce_prompt_admission(&req.prompt)?;

    let resolved = crate::runtime_support::resolve_provider(
        &app,
        req.model_profile_id,
        req.provider,
        req.model,
    )?;
    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-distill-{now}"));
    let progress_sink = crate::runtime_support::make_progress_sink(&sse_hub);
    let cancel_guard = CancelOnDrop::new();

    let resp = app
        .ai_architect()
        .distill_spec_with_progress(
            resolved.provider.as_ref(),
            &DistillSpecRequest {
                prompt: req.prompt,
                request_id,
                actor: ApprovalActor::WebUser,
                model_profile_id: None,
                provider: None,
                model: resolved.effective_model,
                max_output_tokens: resolved
                    .max_output_tokens
                    .unwrap_or(DISTILL_DEFAULT_MAX_OUTPUT_TOKENS),
            },
            cancel_guard.flag(),
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(AiDistillSpecResponseDto {
        api_version: API_CONTRACT_VERSION,
        request_id: resp.request_id,
        provider_id: resp.provider_id,
        model_id: resp.model_id,
        brief_markdown: resp.brief_markdown,
        input_chars: resp.input_chars,
        output_chars: resp.output_chars,
        detected_services: resp.detected_services,
        prompt_redactions: resp.prompt_redactions,
        mode: resp.mode,
    }))
}

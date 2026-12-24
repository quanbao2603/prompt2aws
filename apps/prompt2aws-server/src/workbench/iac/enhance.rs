//! AI-enhanced IaC route (`POST /api/v1/documents/{id}/iac/ai-enhance`).

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{EnhanceIacRequest, IacEmitOverrides, ENHANCE_DEFAULT_MAX_OUTPUT_TOKENS};
use p2a_ports::ApprovalActor;
use serde::Deserialize;

use super::bare::parse_iac_target_format;
use super::projection::load_doc_and_project_iac_bundle;
use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, SseEventHub};

#[derive(Debug, Default, Deserialize)]
pub struct IacAiEnhanceRequestDto {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub all_pages: bool,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub provider_version: Option<String>,
    #[serde(default)]
    pub include_default_tags: bool,
    #[serde(default)]
    pub extra_tags: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

/// `POST /api/v1/documents/{id}/iac/ai-enhance` — Read-only AI-enhanced IaC suggestion with Rust HCL validation.
pub async fn workbench_iac_ai_enhance_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<IacAiEnhanceRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let format = parse_iac_target_format(req.format.as_deref())?;
    let all_pages = req.all_pages;
    let page_id = req
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let resolved = crate::runtime_support::resolve_provider(
        &app,
        req.model_profile_id,
        req.provider,
        req.model,
    )?;
    let overrides = IacEmitOverrides {
        project_name: req
            .project_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        region: req
            .region
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        environment: req
            .environment
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        provider_version: req
            .provider_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        include_default_tags: req.include_default_tags,
        extra_tags: req.extra_tags,
    };
    let (doc, bundle) = load_doc_and_project_iac_bundle(
        &app,
        id.clone(),
        page_id.clone(),
        all_pages,
        format,
        Some(overrides.clone()),
    )
    .await?;
    if req.instructions.as_deref().is_some_and(|s| s.len() > 4096) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_INPUT",
            "instructions must not exceed 4096 bytes",
            false,
        ));
    }
    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-iac-enh-{now}"));
    let progress_sink = crate::runtime_support::make_progress_sink(&sse_hub);
    let cancel_guard = CancelOnDrop::new();

    let enhance_req = EnhanceIacRequest {
        document_id: id.clone(),
        page_id: if all_pages { None } else { page_id },
        format,
        baseline_files: bundle.files,
        instructions: req.instructions,
        overrides,
        request_id,
        model: resolved.effective_model.clone(),
        max_output_tokens: resolved
            .max_output_tokens
            .unwrap_or(ENHANCE_DEFAULT_MAX_OUTPUT_TOKENS),
    };
    let _ = ApprovalActor::WebUser;

    let enhancement = app
        .ai_architect()
        .enhance_iac_with_progress(
            resolved.provider.as_ref(),
            &doc,
            &enhance_req,
            cancel_guard.flag(),
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "enhancement": enhancement
    })))
}

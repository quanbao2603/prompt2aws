//! Architecture Specification generation route (`POST /api/v1/documents/{id}/spec/generate`).

use axum::extract::{Path as AxumPath, State};
use axum::Json;
use p2a_application::GenerateSpecRequest;
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{doc_not_found_error, server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::AppFacadeState;

#[derive(Debug, Default, Deserialize)]
pub struct GenerateSpecRequestDto {
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

/// `POST /api/v1/documents/{id}/spec/generate` — Read-only Architecture Specification generator
/// (`mode: "offline"` deterministic Rust baseline, or `mode: "ai"` AI-enhanced Markdown).
pub async fn generate_spec_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<GenerateSpecRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mode = req
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("offline")
        .to_ascii_lowercase();
    let page_id = req
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let region = req
        .region
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let resolved = if mode == "ai" {
        Some(crate::runtime_support::resolve_provider(
            &app,
            req.model_profile_id,
            req.provider,
            req.model,
        )?)
    } else {
        None
    };

    let services = app.services_arc();
    let doc_id = id.clone();
    let pid = page_id.clone();
    let reg = region.clone();
    let now = unix_now_secs();
    let (doc, baseline) = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .document_queries()
            .get_document(&doc_id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        let spec = services
            .governance_drift()
            .generate_architecture_spec(
                &doc,
                &GenerateSpecRequest {
                    page_id: pid,
                    region: reg,
                    include_pricing: true,
                    include_findings: true,
                    now_epoch_secs: now,
                },
            )
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>((doc, spec))
    })
    .await
    .map_err(server_join_error)??;

    let final_spec = if let Some(resolved) = resolved {
        let cancel = CancelOnDrop::new();
        let request_id = format!("spec_{}_{}", doc.meta.id, now);
        app.services_arc()
            .ai_architect()
            .enhance_architecture_spec_with_ai(
                resolved.provider.as_ref(),
                &baseline,
                &request_id,
                resolved.effective_model.clone(),
                cancel.flag(),
            )
            .await
            .map_err(ApiError::from_app)?
    } else {
        baseline
    };

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": id,
        "spec": final_spec
    })))
}

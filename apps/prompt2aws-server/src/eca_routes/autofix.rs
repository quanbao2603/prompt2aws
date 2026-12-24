//! Well-Architected 1-click Auto-Fix preview handler (`POST /api/v1/documents/{id}/review/autofix-preview`).

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{ApplicationError, FindingAutoFixRequest};
use p2a_ports::ApprovalActor;
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, ProposalCacheState};

/// Request body for `POST /api/v1/documents/{id}/review/autofix-preview`.
#[derive(Debug, Deserialize)]
pub struct AutofixPreviewRequestDto {
    pub finding_id: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default)]
    pub page_id: Option<String>,
}

/// `POST /api/v1/documents/{id}/review/autofix-preview` — Previews a 1-click Well-Architected Auto-Fix
/// and caches a signed one-time `ApprovalToken` in [`ProposalCacheState`] for `POST /ai/commit`.
pub async fn review_autofix_preview_handler(
    State(app): State<AppFacadeState>,
    State(proposal_cache): State<ProposalCacheState>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<AutofixPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let app_for_policy = app.clone();
    let now = unix_now_secs();
    let cancel_guard = CancelOnDrop::new();
    let cancel_flag = cancel_guard.arc();
    let (af_preview, ai_preview, token) = tokio::task::spawn_blocking(move || {
        let policy_budget_usd = app_for_policy.resolve_policy_budget_usd()?;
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
        if let Some(ref pid) = req.page_id {
            let trimmed = pid.trim();
            if !trimmed.is_empty() && !doc.pages.iter().any(|p| p.id == trimmed) {
                return Err(ApiError::from_app(ApplicationError::PageNotFound {
                    page_id: trimmed.to_string(),
                }));
            }
        }
        let snap = services.catalog.snapshot();
        let af_preview = services
            .governance_drift()
            .preview_finding_autofix_with_budget_policy(FindingAutoFixRequest {
                doc: &doc,
                registry: &snap,
                finding_id: &req.finding_id,
                policy_budget_usd,
                request_budget_usd: req.monthly_budget_usd,
                now_epoch_secs: now,
                cancel: cancel_flag.as_ref(),
            })
            .map_err(ApiError::from_app)?;

        let nonce = services
            .auth_model()
            .random_nonce_hex()
            .map_err(ApiError::from_app)?;
        let proposal_id = format!("prop_af_{}", &nonce[..16.min(nonce.len())]);
        let ai_preview = services
            .ai_architect()
            .build_autofix_proposal_preview(&doc, &af_preview, proposal_id, nonce, now, 900)
            .map_err(ApiError::from_app)?;
        let token = services
            .ai_architect()
            .issue_signed_ai_token(&ai_preview, ApprovalActor::WebUser)
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>((af_preview, ai_preview, token))
    })
    .await
    .map_err(server_join_error)??;

    let proposal_id = ai_preview.provenance.proposal_id.clone();
    let resp = serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposal_id": proposal_id,
        "document_id": ai_preview.provenance.document_id,
        "document_revision": ai_preview.provenance.base_document_revision,
        "status": ai_preview.status,
        "provenance": ai_preview.provenance,
        "diff": ai_preview.diff,
        "validation": ai_preview.validation,
        "preview_layout": ai_preview.layout_preview,
        "requires_approval": true,
        "auto_fix": af_preview.auto_fix,
        "proposed_document": af_preview.proposed_document,
        "guardrail_preview": af_preview.guardrail_preview,
        "budget_evaluation": af_preview.guardrail_preview.budget_evaluation,
        "effective_monthly_budget_usd": af_preview.guardrail_preview.budget_evaluation.effective_monthly_budget_usd,
        "estimate_status": af_preview.guardrail_preview.budget_evaluation.estimate_status,
        "monthly_budget_estimate_enforced": af_preview.guardrail_preview.budget_evaluation.monthly_budget_estimate_enforced,
        "monthly_budget_enforced": af_preview.guardrail_preview.budget_evaluation.monthly_budget_enforced,
        "after_layout": af_preview.after_layout,
        "edit_gate_fingerprint": af_preview.edit_gate_fingerprint,
        "committed": false
    });
    proposal_cache.insert_proposal(proposal_id, ai_preview, Some(token), now);
    Ok(Json(resp))
}

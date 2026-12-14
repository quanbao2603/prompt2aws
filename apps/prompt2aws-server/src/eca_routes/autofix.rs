//! Well-Architected 1-click Auto-Fix preview handler (`POST /api/v1/documents/{id}/review/autofix-preview`).

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_ai::{summarize_topology_patch, SemanticHealStatus};
use p2a_application::{AiProposalPreview, ApplicationError, ProposalProvenance};
use p2a_ports::{AiProviderCapabilities, ApprovalActor, ApprovalDecision, NetworkState};
use p2a_schema::{fingerprint_full, ArchitectureDocument};
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::ServerState;

/// Request body for `POST /api/v1/documents/{id}/review/autofix-preview`.
#[derive(Debug, Deserialize)]
pub struct AutofixPreviewRequestDto {
    pub finding_id: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default)]
    pub page_id: Option<String>,
}

fn build_autofix_ai_proposal(
    doc: &ArchitectureDocument,
    af_preview: &p2a_application::FindingAutoFixPreview,
    proposal_id: String,
    nonce: String,
    now: u64,
) -> AiProposalPreview {
    let page_id = af_preview.auto_fix.patch.target_page_id.clone();
    let diff = doc
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .map(|page| summarize_topology_patch(page, &af_preview.auto_fix.patch));
    let base_full_fingerprint = fingerprint_full(doc).unwrap_or_default();
    let provenance = ProposalProvenance {
        proposal_id,
        document_id: doc.meta.id.clone(),
        page_id,
        base_document_revision: doc.document_revision,
        base_topology_fingerprint: af_preview.edit_gate_fingerprint.clone(),
        base_full_fingerprint,
        provider_id: "p2a-well-architected".to_string(),
        model_id: af_preview.auto_fix.rule_id.clone(),
        request_id: format!("autofix:{}", af_preview.auto_fix.finding_id),
        capabilities: AiProviderCapabilities {
            provider_id: "p2a-well-architected".to_string(),
            model_id: af_preview.auto_fix.rule_id.clone(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 0,
            max_output_tokens: 0,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        },
        created_at_epoch_secs: now,
        expires_at_epoch_secs: now.saturating_add(900),
        nonce,
        prompt_redactions: 0,
    };

    AiProposalPreview {
        status: SemanticHealStatus::ReadyForApproval,
        provenance,
        rounds_used: 0,
        traces: Vec::new(),
        proposed_document: Some(af_preview.proposed_document.clone()),
        pass1_document: None,
        patch: Some(af_preview.auto_fix.patch.clone()),
        diff,
        conflicts: Vec::new(),
        validation: af_preview.after_layout.validation.clone(),
        layout_preview: af_preview.after_layout.layouts.first().cloned(),
        page_layouts: af_preview.after_layout.layouts.clone(),
        blueprint: None,
        coverage_report: None,
        long_spec_provenance: None,
        normalization_report: None,
        approval_decision: ApprovalDecision::RequiresApproval {
            reason: "Well-Architected auto-fix requires user approval".to_string(),
            summary: af_preview.auto_fix.summary.clone(),
        },
        requires_approval: true,
        last_raw_response_redacted: None,
    }
}

/// `POST /api/v1/documents/{id}/review/autofix-preview` — Previews a 1-click Well-Architected Auto-Fix
/// and caches a signed one-time `ApprovalToken` in `ServerState` for `POST /ai/commit`.
pub async fn review_autofix_preview_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<AutofixPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_for_policy = Arc::clone(&state);
    let now = unix_now_secs();
    let cancel_guard = CancelOnDrop::new();
    let cancel_flag = cancel_guard.arc();
    let (af_preview, ai_preview, token) = tokio::task::spawn_blocking(move || {
        let policy_budget_usd = state_for_policy.resolve_policy_budget_usd()?;
        let Some(doc) = services
            .workspace()
            .open_document(&doc_id)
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
            .governance
            .preview_finding_autofix_with_budget_policy(
                &doc,
                &snap,
                &req.finding_id,
                policy_budget_usd,
                req.monthly_budget_usd,
                now,
                cancel_flag.as_ref(),
            )
            .map_err(ApiError::from_app)?;

        let nonce = generate_random_nonce().map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "SECURITY_RNG_ERROR",
                err,
                false,
            )
        })?;
        let proposal_id = format!("prop_af_{}", &nonce[..16.min(nonce.len())]);
        let ai_preview = build_autofix_ai_proposal(&doc, &af_preview, proposal_id, nonce, now);
        let token = services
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
    state.insert_proposal(proposal_id, ai_preview, Some(token), now);
    Ok(Json(resp))
}

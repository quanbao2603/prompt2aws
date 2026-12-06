//! Executable Cloud Architecture (`ECA-7`) `/api/v1` endpoints:
//! - `GET  /api/v1/documents/{id}/review` — 6-pillar Well-Architected + Security/Cost Guardrails
//! - `POST /api/v1/documents/{id}/iac/validate` — Pure offline HCL static & security validator
//! - `POST /api/v1/documents/{id}/drift/compare` — Multi-source DriftReport + bidirectional sync proposals
//! - `POST /api/v1/import/iac-preview` — Terraform HCL / `show -json` / CloudFormation / CDK preview
//!
//! All handlers are thin HTTP adapters calling `Arc<AppServices>` inside
//! `tokio::task::spawn_blocking` (`AGENTS.md` §3.2 & §12).

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_ai::{summarize_topology_patch, SemanticHealStatus};
use p2a_application::{
    parse_guardrail_policy, AiProposalPreview, ApplicationError, ProposalProvenance,
};
use p2a_ports::{
    AiProviderCapabilities, ApprovalActor, ApprovalDecision, NetworkState, RuntimeRunRecord,
};
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use serde::Deserialize;

use crate::dto::{
    ApiError, DriftCompareRequestDto, IacImportPreviewRequestDto, IacValidateRequestDto,
    API_CONTRACT_VERSION,
};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::ServerState;

fn filter_doc_for_page(
    doc: ArchitectureDocument,
    page_id: Option<String>,
) -> Result<ArchitectureDocument, ApiError> {
    let Some(pid) = page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return Ok(doc);
    };
    let Some(page) = doc.pages.iter().find(|p| p.id == pid).cloned() else {
        return Err(ApiError::from_app(ApplicationError::PageNotFound {
            page_id: pid,
        }));
    };
    let mut filtered = doc;
    filtered.pages = vec![page];
    Ok(filtered)
}

/// Query parameters for `GET /api/v1/documents/{id}/review` (ECA-7 + multi-page `page_id`).
#[derive(Debug, Default, Deserialize)]
pub struct ReviewRouteQuery {
    pub budget: Option<f64>,
    #[serde(default)]
    pub strict: bool,
    #[serde(default)]
    pub include_not_applicable: bool,
    #[serde(default)]
    pub page_id: Option<String>,
}

/// `GET /api/v1/documents/{id}/review` — Well-Architected & Security/Cost Guardrails review (read-only).
pub async fn review_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Query(q): Query<ReviewRouteQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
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
        let doc_for_review = filter_doc_for_page(doc.clone(), q.page_id)?;
        let bundle = services
            .governance
            .review_document(
                &doc_for_review,
                q.budget,
                Vec::new(),
                now,
                q.strict,
                q.include_not_applicable,
            )
            .map_err(ApiError::from_app)?;

        // Persist non-destructive audit/review artifact into local SQLite runtime_runs.
        let fp = fingerprint_topology(&doc_for_review).unwrap_or_default();
        let run_id = format!("waf_{}_{}", doc.meta.id, now);
        services
            .runtime_runs
            .save_run(&RuntimeRunRecord {
                run_id,
                document_id: doc.meta.id.clone(),
                kind: "architecture_findings".to_string(),
                status: if bundle.review.guardrail_passed {
                    "completed".to_string()
                } else {
                    "blocked".to_string()
                },
                engine_version: bundle.review.engine_version.clone(),
                document_revision: doc.document_revision,
                fingerprint: fp,
                artifact: serde_json::json!({
                    "ruleset_version": bundle.review.ruleset_version,
                    "ruleset_hash": bundle.review.ruleset_hash,
                    "summary": bundle.review.summary,
                    "guardrail_passed": bundle.review.guardrail_passed,
                }),
                created_at_epoch_secs: now,
                expires_at_epoch_secs: None,
            })
            .map_err(ApiError::from_app)?;

        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "bundle": bundle
        }))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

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
    let now = unix_now_secs();
    let cancel_guard = CancelOnDrop::new();
    let cancel_flag = cancel_guard.arc();
    let (af_preview, ai_preview, token) = tokio::task::spawn_blocking(move || {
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
            .preview_finding_autofix(
                &doc,
                &snap,
                &req.finding_id,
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
        "after_layout": af_preview.after_layout,
        "edit_gate_fingerprint": af_preview.edit_gate_fingerprint,
        "committed": false
    });
    state.insert_proposal(proposal_id, ai_preview, Some(token), now);
    Ok(Json(resp))
}

/// `POST /api/v1/documents/{id}/iac/validate` — Pure offline HCL static & security validator.
pub async fn validate_document_iac_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<IacValidateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let payload = tokio::task::spawn_blocking(move || {
        let files: BTreeMap<String, String> = if let Some(supplied) = req.files {
            supplied
        } else {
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
            let bundle = services
                .iac
                .generate_terraform_bundle(&doc, req.page_id.as_deref(), Default::default())
                .map_err(ApiError::from_app)?;
            bundle.files
        };

        let files_count = files.len();
        let report = services.iac.validate_hcl_offline(&files);
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "document_id": doc_id,
            "files_validated": files_count,
            "report": report
        }))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

/// `POST /api/v1/documents/{id}/drift/compare` — Compare diagram against Terraform HCL / JSON / CloudFormation.
pub async fn drift_compare_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftCompareRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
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
        let source_id = req
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "uploaded-iac".to_string());
        let policy = parse_guardrail_policy(req.policy.as_deref());
        let observed_at = format!("epoch:{now}");
        let comparison = services
            .governance
            .compare_diagram_against_iac(
                &doc,
                &req.source_kind,
                &source_id,
                &req.content,
                policy,
                &observed_at,
            )
            .map_err(ApiError::from_app)?;

        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "requires_approval": true,
            "comparison": comparison
        }))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

/// `POST /api/v1/import/iac-preview` — Preview Terraform HCL, `show -json`, or CloudFormation/CDK import.
pub async fn import_iac_preview_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<IacImportPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let payload = tokio::task::spawn_blocking(move || {
        let source_id = req
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "iac-preview".to_string());
        let preview = services
            .governance
            .import_iac_preview(&req.source_kind, &source_id, &req.content)
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "requires_approval": true,
            "preview": preview
        }))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

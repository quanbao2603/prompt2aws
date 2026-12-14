//! Well-Architected & Security/Cost Guardrails review handler (`GET /api/v1/documents/{id}/review`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_ai::summarize_topology_patch;
use p2a_application::{
    resolve_effective_monthly_budget_usd, ApplicationError, RenderArchitectureRequest,
};
use p2a_ports::RuntimeRunRecord;
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyPatch};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::ServerState;

pub(crate) fn normalize_page_id(page_id: Option<String>) -> Option<String> {
    page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn filter_doc_for_page(
    doc: ArchitectureDocument,
    page_id: Option<&str>,
) -> Result<ArchitectureDocument, ApiError> {
    let Some(pid) = page_id else {
        return Ok(doc);
    };
    let Some(page) = doc.pages.iter().find(|p| p.id == pid).cloned() else {
        return Err(ApiError::from_app(ApplicationError::PageNotFound {
            page_id: pid.to_string(),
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
    let state_for_policy = Arc::clone(&state);
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
        let policy_budget_usd = state_for_policy.resolve_policy_budget_usd()?;
        let waivers_snap = state_for_policy.load_workspace_waivers_snapshot()?;
        let waivers = waivers_snap.waivers;
        let _ = resolve_effective_monthly_budget_usd(policy_budget_usd, q.budget)
            .map_err(ApiError::from_app)?;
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
        let normalized_page = normalize_page_id(q.page_id.clone());
        let doc_for_review = filter_doc_for_page(doc.clone(), normalized_page.as_deref())?;
        let bundle = services
            .governance
            .review_document_with_budget_policy(
                &doc_for_review,
                policy_budget_usd,
                q.budget,
                waivers,
                now,
                q.strict,
                q.include_not_applicable,
            )
            .map_err(ApiError::from_app)?;

        // Dedupe SQLite runtime_runs writes for repeated identical GET /review queries (W-P0-7).
        let fp = fingerprint_topology(&doc_for_review).unwrap_or_default();
        let status = if bundle.review.guardrail_passed {
            "completed".to_string()
        } else {
            "blocked".to_string()
        };
        let budget_val = serde_json::json!(q.budget);
        let eff_budget_val = serde_json::json!(bundle.budget_evaluation.effective_monthly_budget_usd);
        let page_val = serde_json::json!(normalized_page);
        let latest = services
            .runtime_runs
            .list_runs(&doc.meta.id, Some("architecture_findings"), 1)
            .map_err(ApiError::from_app)?;
        let already_recorded = latest.first().is_some_and(|prev| {
            prev.document_revision == doc.document_revision
                && prev.fingerprint == fp
                && prev.status == status
                && prev.engine_version == bundle.review.engine_version
                && prev.artifact.get("ruleset_hash").and_then(|v| v.as_str())
                    == Some(bundle.review.ruleset_hash.as_str())
                && prev.artifact.get("budget") == Some(&budget_val)
                && prev.artifact.get("effective_budget") == Some(&eff_budget_val)
                && prev.artifact.get("strict").and_then(|v| v.as_bool()) == Some(q.strict)
                && prev
                    .artifact
                    .get("include_not_applicable")
                    .and_then(|v| v.as_bool())
                    == Some(q.include_not_applicable)
                && prev.artifact.get("page_id") == Some(&page_val)
                && prev.artifact.get("waived_count").and_then(|v| v.as_u64())
                    == Some(bundle.review.summary.waived_count as u64)
                && prev
                    .artifact
                    .get("expired_waivers_count")
                    .and_then(|v| v.as_u64())
                    == Some(bundle.review.summary.expired_waivers_count as u64)
        });

        if !already_recorded {
            static WAF_RUN_SEQ: AtomicU64 = AtomicU64::new(1);
            let seq = WAF_RUN_SEQ.fetch_add(1, Ordering::Relaxed);
            let nonce = generate_random_nonce().unwrap_or_else(|_| format!("{seq:08x}"));
            let short_nonce: String = nonce.chars().take(8).collect();
            let run_id = format!("waf_{}_{}_{}_{}", doc.meta.id, now, seq, short_nonce);
            services
                .runtime_runs
                .save_run(&RuntimeRunRecord {
                    run_id,
                    document_id: doc.meta.id.clone(),
                    kind: "architecture_findings".to_string(),
                    status,
                    engine_version: bundle.review.engine_version.clone(),
                    document_revision: doc.document_revision,
                    fingerprint: fp,
                    artifact: serde_json::json!({
                        "ruleset_version": bundle.review.ruleset_version,
                        "ruleset_hash": bundle.review.ruleset_hash,
                        "summary": bundle.review.summary,
                        "guardrail_passed": bundle.review.guardrail_passed,
                        "budget": budget_val,
                        "effective_budget": eff_budget_val,
                        "strict": q.strict,
                        "include_not_applicable": q.include_not_applicable,
                        "page_id": page_val,
                        "waived_count": bundle.review.summary.waived_count,
                        "expired_waivers_count": bundle.review.summary.expired_waivers_count,
                    }),
                    created_at_epoch_secs: now,
                    expires_at_epoch_secs: None,
                })
                .map_err(ApiError::from_app)?;
        }

        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "effective_monthly_budget_usd": bundle.budget_evaluation.effective_monthly_budget_usd,
            "estimate_status": bundle.budget_evaluation.estimate_status,
            "budget_evaluation": bundle.budget_evaluation,
            "monthly_budget_estimate_enforced": bundle.budget_evaluation.monthly_budget_estimate_enforced,
            "monthly_budget_enforced": bundle.budget_evaluation.monthly_budget_enforced,
            "bundle": bundle
        }))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

#[derive(Debug, Deserialize)]
pub struct DriftPreviewDiagramRequestDto {
    pub topology_patch: TopologyPatch,
}

/// `POST /api/v1/documents/{id}/drift/preview-diagram` — Non-mutating on-canvas visual preview
/// for `iac_to_diagram` drift proposals (`W-P2-3`).
pub async fn preview_drift_diagram_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftPreviewDiagramRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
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
        let page_id = req.topology_patch.target_page_id.clone();
        let diff = doc
            .pages
            .iter()
            .find(|p| p.id == page_id)
            .map(|page| summarize_topology_patch(page, &req.topology_patch));
        let proposed_doc = match apply_topology_patch(&doc, &req.topology_patch)
            .map_err(|e| ApiError::from_app(ApplicationError::Schema(e)))?
        {
            PatchApplyOutcome::Applied { document, .. } => *document,
            PatchApplyOutcome::Conflict { conflict } => {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "PATCH_CONFLICT",
                    conflict.message,
                    false,
                ));
            }
        };
        let rendered = services
            .render_architecture(
                &proposed_doc,
                &RenderArchitectureRequest {
                    page_id: Some(page_id),
                    ..Default::default()
                },
                cancel.as_ref(),
            )
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "document_id": doc_id,
            "proposed_document": proposed_doc,
            "page_layouts": rendered.layouts,
            "validation": rendered.validation,
            "diff": diff,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}

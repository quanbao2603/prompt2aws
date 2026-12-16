//! Well-Architected & Security/Cost Guardrails review handlers:
//! - `GET  /api/v1/documents/{id}/review` (strictly read-only evaluation)
//! - `POST /api/v1/documents/{id}/review/runs` (executes review & persists deduped `architecture_findings` run)

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{
    resolve_effective_monthly_budget_usd, AppServices, ApplicationError, ArchitectureReviewBundle,
    ReviewDocumentRequest,
};
use p2a_ports::RuntimeRunRecord;
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::AppFacadeState;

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

/// Query / optional body parameters for `GET /review` and `POST /review/runs` (ECA-7 + multi-page `page_id`).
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

struct EvaluatedReview {
    doc: ArchitectureDocument,
    doc_for_review: ArchitectureDocument,
    normalized_page: Option<String>,
    bundle: ArchitectureReviewBundle,
}

fn parse_review_run_params(
    query: ReviewRouteQuery,
    body: &[u8],
) -> Result<ReviewRouteQuery, ApiError> {
    if body.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(query);
    }
    let body_params: ReviewRouteQuery = serde_json::from_slice(body).map_err(|err| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_INPUT",
            format!("invalid review run JSON body: {err}"),
            false,
        )
    })?;
    Ok(ReviewRouteQuery {
        budget: body_params.budget.or(query.budget),
        strict: query.strict || body_params.strict,
        include_not_applicable: query.include_not_applicable || body_params.include_not_applicable,
        page_id: body_params.page_id.or(query.page_id),
    })
}

fn evaluate_review(
    app: &AppFacadeState,
    services: &AppServices,
    doc_id: &str,
    q: &ReviewRouteQuery,
    now: u64,
) -> Result<EvaluatedReview, ApiError> {
    let policy_budget_usd = app.resolve_policy_budget_usd()?;
    let waivers = app.load_workspace_waivers_snapshot()?.waivers;
    let _ = resolve_effective_monthly_budget_usd(policy_budget_usd, q.budget)
        .map_err(ApiError::from_app)?;
    let Some(doc) = services
        .document_queries()
        .get_document(doc_id)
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
        .governance_drift()
        .review_document_with_budget_policy(ReviewDocumentRequest {
            doc: &doc_for_review,
            policy_budget_usd,
            request_budget_usd: q.budget,
            waivers,
            now_epoch_secs: now,
            strict_guardrails: q.strict,
            include_not_applicable: q.include_not_applicable,
        })
        .map_err(ApiError::from_app)?;
    Ok(EvaluatedReview {
        doc,
        doc_for_review,
        normalized_page,
        bundle,
    })
}

fn build_review_response_payload(
    doc: &ArchitectureDocument,
    bundle: &ArchitectureReviewBundle,
    run_meta: Option<(&str, bool)>,
) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "effective_monthly_budget_usd": bundle.budget_evaluation.effective_monthly_budget_usd,
        "estimate_status": bundle.budget_evaluation.estimate_status,
        "budget_evaluation": bundle.budget_evaluation,
        "monthly_budget_estimate_enforced": bundle.budget_evaluation.monthly_budget_estimate_enforced,
        "monthly_budget_enforced": bundle.budget_evaluation.monthly_budget_enforced,
        "bundle": bundle
    });
    if let Some((run_id, deduplicated)) = run_meta {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("run_id".to_string(), serde_json::json!(run_id));
            obj.insert("deduplicated".to_string(), serde_json::json!(deduplicated));
        }
    }
    payload
}

/// `GET /api/v1/documents/{id}/review` — Strictly read-only Well-Architected & Security/Cost Guardrails review.
pub async fn review_document_handler(
    State(app): State<AppFacadeState>,
    AxumPath(doc_id): AxumPath<String>,
    Query(q): Query<ReviewRouteQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
        let eval = evaluate_review(&app, &services, &doc_id, &q, now)?;
        Ok::<_, ApiError>(build_review_response_payload(&eval.doc, &eval.bundle, None))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

/// `POST /api/v1/documents/{id}/review/runs` — Executes review and persists deduped
/// `architecture_findings` `RuntimeRunRecord` using hard-fail CSPRNG (`S0-7`).
pub async fn create_review_run_handler(
    State(app): State<AppFacadeState>,
    AxumPath(doc_id): AxumPath<String>,
    Query(q): Query<ReviewRouteQuery>,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let params = parse_review_run_params(q, &body)?;
    let services = app.services_arc();
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
        let eval = evaluate_review(&app, &services, &doc_id, &params, now)?;
        let fp = fingerprint_topology(&eval.doc_for_review).unwrap_or_default();
        let status = if eval.bundle.review.guardrail_passed {
            "completed".to_string()
        } else {
            "blocked".to_string()
        };
        let budget_val = serde_json::json!(params.budget);
        let eff_budget_val =
            serde_json::json!(eval.bundle.budget_evaluation.effective_monthly_budget_usd);
        let page_val = serde_json::json!(eval.normalized_page);
        let proposals = services.proposal_workflow();
        let latest = proposals
            .list_runs(&eval.doc.meta.id, Some("architecture_findings"), 1)
            .map_err(ApiError::from_app)?;
        let matching_run_id = latest.first().and_then(|prev| {
            let same = prev.document_revision == eval.doc.document_revision
                && prev.fingerprint == fp
                && prev.status == status
                && prev.engine_version == eval.bundle.review.engine_version
                && prev.artifact.get("ruleset_hash").and_then(|v| v.as_str())
                    == Some(eval.bundle.review.ruleset_hash.as_str())
                && prev.artifact.get("budget") == Some(&budget_val)
                && prev.artifact.get("effective_budget") == Some(&eff_budget_val)
                && prev.artifact.get("strict").and_then(|v| v.as_bool()) == Some(params.strict)
                && prev
                    .artifact
                    .get("include_not_applicable")
                    .and_then(|v| v.as_bool())
                    == Some(params.include_not_applicable)
                && prev.artifact.get("page_id") == Some(&page_val)
                && prev.artifact.get("waived_count").and_then(|v| v.as_u64())
                    == Some(eval.bundle.review.summary.waived_count as u64)
                && prev
                    .artifact
                    .get("expired_waivers_count")
                    .and_then(|v| v.as_u64())
                    == Some(eval.bundle.review.summary.expired_waivers_count as u64);
            same.then(|| prev.run_id.clone())
        });

        let (run_id, deduplicated) = if let Some(existing_id) = matching_run_id {
            (existing_id, true)
        } else {
            let nonce = services
                .auth_model()
                .random_nonce_hex()
                .map_err(ApiError::from_app)?;
            let short_nonce: String = nonce.chars().take(16).collect();
            let new_run_id = format!("waf_{}_{}_{}", eval.doc.meta.id, now, short_nonce);
            proposals
                .save_run(&RuntimeRunRecord {
                    run_id: new_run_id.clone(),
                    document_id: eval.doc.meta.id.clone(),
                    kind: "architecture_findings".to_string(),
                    status,
                    engine_version: eval.bundle.review.engine_version.clone(),
                    document_revision: eval.doc.document_revision,
                    fingerprint: fp,
                    artifact: serde_json::json!({
                        "ruleset_version": eval.bundle.review.ruleset_version,
                        "ruleset_hash": eval.bundle.review.ruleset_hash,
                        "summary": eval.bundle.review.summary,
                        "guardrail_passed": eval.bundle.review.guardrail_passed,
                        "budget": budget_val,
                        "effective_budget": eff_budget_val,
                        "strict": params.strict,
                        "include_not_applicable": params.include_not_applicable,
                        "page_id": page_val,
                        "waived_count": eval.bundle.review.summary.waived_count,
                        "expired_waivers_count": eval.bundle.review.summary.expired_waivers_count,
                    }),
                    created_at_epoch_secs: now,
                    expires_at_epoch_secs: None,
                })
                .map_err(ApiError::from_app)?;
            (new_run_id, false)
        };

        Ok::<_, ApiError>(build_review_response_payload(
            &eval.doc,
            &eval.bundle,
            Some((&run_id, deduplicated)),
        ))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

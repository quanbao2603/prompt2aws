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
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::parse_guardrail_policy;
use p2a_ports::RuntimeRunRecord;
use p2a_schema::fingerprint_topology;

use crate::dto::{
    ApiError, DriftCompareRequestDto, IacImportPreviewRequestDto, IacValidateRequestDto,
    ReviewQuery, API_CONTRACT_VERSION,
};
use crate::state::ServerState;

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `GET /api/v1/documents/{id}/review` — Well-Architected & Security/Cost Guardrails review (read-only).
pub async fn review_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Query(q): Query<ReviewQuery>,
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
        let bundle = services
            .governance
            .review_document(
                &doc,
                q.budget,
                Vec::new(),
                now,
                q.strict,
                q.include_not_applicable,
            )
            .map_err(ApiError::from_app)?;

        // Persist non-destructive audit/review artifact into local SQLite runtime_runs.
        let fp = fingerprint_topology(&doc).unwrap_or_default();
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
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    Ok(Json(payload))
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
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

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
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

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
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    Ok(Json(payload))
}

//! Executable Cloud Architecture (`ECA-7`) `/api/v1` endpoints:
//! - `GET  /api/v1/documents/{id}/review` — 6-pillar Well-Architected + Security/Cost Guardrails
//! - `POST /api/v1/documents/{id}/iac/validate` — Pure offline HCL static & security validator
//! - `POST /api/v1/documents/{id}/drift/compare` — Multi-source DriftReport + bidirectional sync proposals
//! - `POST /api/v1/import/iac-preview` — Terraform HCL / `show -json` / CloudFormation / CDK preview
//!
//! All handlers are thin HTTP adapters calling `p2a-application::ArchitectureGovernanceService`
//! inside `tokio::task::spawn_blocking` (`AGENTS.md` §3.2 & §12).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{ArchitectureGovernanceService, WorkspaceDocumentService};
use p2a_drift::SourceOfTruthPolicy;
use p2a_iac::generate_terraform_bundle;
use p2a_ports::{RuntimeRunRecord, RuntimeRunRepository};
use p2a_schema::fingerprint_topology;
use p2a_validator::ValidatorOptions;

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

fn parse_policy(raw: Option<&str>) -> SourceOfTruthPolicy {
    match raw
        .unwrap_or("manual_approval_merge")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "diagram_first" | "diagram_primary" | "diagram" => SourceOfTruthPolicy::DiagramFirst,
        "terraform_first" | "iac_primary" | "iac" => SourceOfTruthPolicy::TerraformFirst,
        "cloud_account_first" | "live_readonly_audit" | "audit" => {
            SourceOfTruthPolicy::CloudAccountFirst
        }
        _ => SourceOfTruthPolicy::ManualApprovalMerge,
    }
}

/// `GET /api/v1/documents/{id}/review` — Well-Architected & Security/Cost Guardrails review (read-only).
pub async fn review_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Query(q): Query<ReviewQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&doc_id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                format!("document '{doc_id}' not found"),
                false,
            ));
        };
        let gov = ArchitectureGovernanceService::new();
        let bundle = gov
            .review_document(
                &doc,
                q.budget,
                Vec::new(),
                now,
                q.strict,
                q.include_not_applicable,
            )
            .map_err(|msg| {
                ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "ECA_REVIEW_ERROR",
                    msg,
                    false,
                )
            })?;

        // Persist non-destructive audit/review artifact into local SQLite runtime_runs.
        let fp = fingerprint_topology(&doc).unwrap_or_default();
        let run_id = format!("waf_{}_{}", doc.meta.id, now);
        let _ = wiring.repo.save_run(&RuntimeRunRecord {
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
        });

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
    let wiring = Arc::clone(&state.wiring);
    let payload = tokio::task::spawn_blocking(move || {
        let files: BTreeMap<String, String> = if let Some(supplied) = req.files {
            supplied
        } else {
            let ws = WorkspaceDocumentService::new(
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                &wiring.policy,
            );
            let Some(doc) = ws.open_document(&doc_id).map_err(ApiError::from_app)? else {
                return Err(ApiError::new(
                    StatusCode::NOT_FOUND,
                    "DOC_NOT_FOUND",
                    format!("document '{doc_id}' not found"),
                    false,
                ));
            };
            let bundle = generate_terraform_bundle(
                &doc,
                &wiring.catalog,
                req.page_id.as_deref(),
                ValidatorOptions::default(),
            )
            .map_err(|e| {
                ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "IAC_GEN_ERROR",
                    e.to_string(),
                    false,
                )
            })?;
            bundle.files
        };

        let files_count = files.len();
        let report = ArchitectureGovernanceService::new().validate_iac_offline(&files);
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
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&doc_id).map_err(ApiError::from_app)? else {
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
        let policy = parse_policy(req.policy.as_deref());
        let observed_at = format!("epoch:{now}");
        let comparison = ArchitectureGovernanceService::new()
            .compare_diagram_against_iac(
                &doc,
                &req.source_kind,
                &source_id,
                &req.content,
                policy,
                &observed_at,
            )
            .map_err(|msg| {
                ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "ECA_DRIFT_ERROR",
                    msg,
                    false,
                )
            })?;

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
    Json(req): Json<IacImportPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let payload = tokio::task::spawn_blocking(move || {
        let source_id = req
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "iac-preview".to_string());
        let preview = ArchitectureGovernanceService::new()
            .import_iac_preview(&req.source_kind, &source_id, &req.content)
            .map_err(|msg| {
                ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "ECA_IMPORT_ERROR",
                    msg,
                    false,
                )
            })?;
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

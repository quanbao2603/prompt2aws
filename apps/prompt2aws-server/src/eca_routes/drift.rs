//! Offline HCL validation & uploaded/pasted drift comparison handlers (`W-P0-5`).

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{
    parse_guardrail_policy, DecideProposalCasRequest, McpProposalDecision,
    DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
use p2a_ports::{ApprovalActor, RuntimeRunRecord};
use p2a_schema::fingerprint_topology;

use crate::dto::{ApiError, DriftCompareRequestDto, IacValidateRequestDto, API_CONTRACT_VERSION};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::ServerState;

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

/// `POST /api/v1/documents/{id}/drift/compare` — Compare diagram against pasted/uploaded IaC
/// and create an approval-gated `drift_sync_proposal` paired with a one-time HMAC `ApprovalToken` (`W-P0-5`).
pub async fn drift_compare_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
    Json(req): Json<DriftCompareRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let nonce = generate_random_nonce().map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY_RNG_ERROR",
            err,
            false,
        )
    })?;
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

        let base_fp = fingerprint_topology(&doc)
            .map_err(|err| ApiError::from_app(p2a_application::ApplicationError::Schema(err)))?;
        let short_nonce: String = nonce.chars().take(16).collect();
        let proposal_id = format!("prop_drift_{short_nonce}");
        services
            .runtime_runs
            .save_run(&RuntimeRunRecord {
                run_id: proposal_id.clone(),
                document_id: doc.meta.id.clone(),
                kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
                status: "pending_approval".to_string(),
                engine_version: "p2a-drift/2".to_string(),
                document_revision: doc.document_revision,
                fingerprint: base_fp.clone(),
                artifact: serde_json::json!({
                    "schema_version": 2,
                    "proposer_actor": ApprovalActor::WebUser.audit_label(),
                    "source_kind": req.source_kind,
                    "direction": "both",
                    "target_rel_path": serde_json::Value::Null,
                    "topology_patch": comparison.source_to_diagram_proposal.topology_patch,
                    "diagram_to_iac_hcl": comparison.diagram_to_iac_proposal.proposed_hcl_preview,
                }),
                created_at_epoch_secs: now,
                expires_at_epoch_secs: Some(now.saturating_add(900)),
            })
            .map_err(ApiError::from_app)?;

        services
            .runtime_runs
            .decide_proposal_cas(
                DecideProposalCasRequest {
                    document_id: Some(doc.meta.id.clone()),
                    proposal_id: proposal_id.clone(),
                    expected_state_revision: Some(0),
                    expected_document_revision: Some(doc.document_revision),
                    reviewer_actor: ApprovalActor::WebUser,
                    decision: McpProposalDecision::MarkApproved { nonce },
                    now_epoch_secs: now,
                },
                None,
            )
            .map_err(ApiError::from_app)?;

        let record = services
            .runtime_runs
            .get_proposal_record(&proposal_id)
            .map_err(ApiError::from_app)?
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "DRIFT_PROPOSAL_MISSING",
                    "created drift proposal could not be reloaded",
                    false,
                )
            })?;
        let approval_token = record
            .artifact
            .get("approval_binding")
            .cloned()
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "DRIFT_APPROVAL_TOKEN_MISSING",
                    "drift proposal approval token missing",
                    false,
                )
            })?;

        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "proposal_id": proposal_id,
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "base_topology_fingerprint": base_fp,
            "requires_approval": true,
            "approval_token": approval_token,
            "comparison": comparison
        }))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}

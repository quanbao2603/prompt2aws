//! AI proposal, generation preview, and approval-gated commit routes (`AGENTS.md` §7).

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_ai::{AiProgressEvent, FnProgressSink, SemanticHealConfig, SemanticHealStatus};
use p2a_application::{
    AiProposalPreview, GenerateTopologyRequest, PatchTopologyRequest, ResolveAiProviderRequest,
};
use p2a_ports::ApprovalActor;
use p2a_schema::fingerprint_topology;

use crate::dto::{
    AiCommitRequestDto, AiGenerateRequestDto, AiProposeRequestDto, ApiError, API_CONTRACT_VERSION,
};
use crate::routes::{doc_not_found_error, server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::ServerState;

fn make_progress_sink(
    state: &Arc<ServerState>,
) -> FnProgressSink<impl Fn(AiProgressEvent) + Send + Sync> {
    let state_for_progress = Arc::clone(state);
    FnProgressSink(move |ev| {
        if let Ok(payload) = serde_json::to_value(ev) {
            state_for_progress.emit_event("ai_progress", payload);
        }
    })
}

fn cache_and_sign_proposal(state: &ServerState, preview: AiProposalPreview, now: u64) -> String {
    let token = if preview.status == SemanticHealStatus::ReadyForApproval {
        state
            .services
            .issue_signed_ai_token(&preview, ApprovalActor::WebUser)
            .ok()
    } else {
        None
    };
    let proposal_id = preview.provenance.proposal_id.clone();
    state.insert_proposal(proposal_id.clone(), preview, token, now);
    proposal_id
}

pub async fn ai_propose_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AiProposeRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let doc_id = id.clone();
    let doc = tokio::task::spawn_blocking(move || services.workspace().open_document(&doc_id))
        .await
        .map_err(server_join_error)?
        .map_err(ApiError::from_app)?
        .ok_or_else(doc_not_found_error)?;

    let image_attachments = match req.image {
        Some(img_dto) => vec![img_dto.into_validated_port()?],
        None => Vec::new(),
    };
    let page_id = req.page_id.unwrap_or_else(|| {
        doc.pages
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "page_main".to_string())
    });

    let resolved = state
        .services
        .models
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: req.model_profile_id,
            provider: req.provider,
            model: req.model,
            ..Default::default()
        })
        .map_err(ApiError::from_app)?;

    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-ai-{now}"));
    let progress_sink = make_progress_sink(&state);
    let cancel_guard = CancelOnDrop::new();

    let preview = state
        .services
        .patch_topology_with_progress(
            resolved.provider.as_ref(),
            &doc,
            &PatchTopologyRequest {
                page_id,
                user_prompt: req.prompt,
                selection: req.selection.into(),
                request_id,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: req.max_heal_rounds.unwrap_or(3),
                    model: resolved.effective_model,
                    image_attachments,
                    ..Default::default()
                },
                layout_options: Default::default(),
            },
            cancel_guard.flag(),
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    let resp = serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposal_id": preview.provenance.proposal_id,
        "document_id": preview.provenance.document_id,
        "status": preview.status,
        "provenance": preview.provenance,
        "rounds_used": preview.rounds_used,
        "traces": preview.traces,
        "diff": preview.diff,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "preview_layout": preview.layout_preview,
        "requires_approval": preview.requires_approval,
        "committed": false
    });
    cache_and_sign_proposal(&state, preview, now);
    Ok(Json(resp))
}

/// `POST /api/v1/documents/generate` — Generates a brand-new architecture preview from natural language (never auto-commits).
pub async fn ai_generate_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<AiGenerateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let image_attachments = match req.image {
        Some(img_dto) => vec![img_dto.into_validated_port()?],
        None => Vec::new(),
    };

    let resolved = state
        .services
        .models
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: req.model_profile_id,
            provider: req.provider,
            model: req.model,
            ..Default::default()
        })
        .map_err(ApiError::from_app)?;

    let now = unix_now_secs();
    let doc_id = req
        .document_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("ai_arch_{}", now % 1_000_000));
    let doc_title = req
        .document_title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "AI Generated AWS Architecture".to_string());
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("web-gen-{now}"));
    let progress_sink = make_progress_sink(&state);
    let cancel_guard = CancelOnDrop::new();

    let preview = state
        .services
        .generate_topology_with_progress(
            resolved.provider.as_ref(),
            &GenerateTopologyRequest {
                document_id: doc_id.clone(),
                document_title: doc_title,
                page_id: "page_main".to_string(),
                page_name: "Main Architecture".to_string(),
                user_prompt: req.prompt,
                request_id,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: req.max_heal_rounds.unwrap_or(3).clamp(1, 5),
                    model: resolved.effective_model,
                    image_attachments,
                    ..Default::default()
                },
                layout_options: Default::default(),
            },
            cancel_guard.flag(),
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    let topo_fp = preview
        .proposed_document
        .as_ref()
        .and_then(|d| fingerprint_topology(d).ok());

    let resp = serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposal_id": preview.provenance.proposal_id,
        "document_id": doc_id,
        "status": preview.status,
        "rounds_used": preview.rounds_used,
        "traces": preview.traces,
        "provenance": preview.provenance,
        "diff": preview.diff,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "proposed_topology_fingerprint": topo_fp,
        "preview_layout": preview.layout_preview,
        "layout_preview": preview.layout_preview,
        "requires_approval": preview.requires_approval,
        "committed": false
    });
    cache_and_sign_proposal(&state, preview, now);
    Ok(Json(resp))
}

pub async fn ai_commit_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AiCommitRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !req.approved {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "APP_APPROVAL_REQUIRED",
            "explicit approved=true is required to commit AI proposal",
            false,
        ));
    }
    if state.is_proposal_committed(&req.proposal_id) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "PROPOSAL_ALREADY_COMMITTED",
            "proposal has already been committed (replay rejected)",
            false,
        ));
    }

    // Clone without removing so Edit Gate 409 conflicts or transient errors never destroy the proposal.
    let cached = state.get_proposal(&req.proposal_id).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "PROPOSAL_NOT_FOUND",
            "proposal not found or expired",
            false,
        )
    })?;

    let effective_token = req.approval_token.or(cached.token);
    let proposal_id = req.proposal_id.clone();
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let (committed, version) = tokio::task::spawn_blocking(move || {
        services.commit_approved_proposal(
            &id,
            &cached.preview,
            req.expected_document_revision,
            req.expected_topology_fingerprint,
            ApprovalActor::WebUser,
            effective_token,
            now,
        )
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    // Only remove from pending cache and record replay tombstone AFTER commit succeeds.
    state.mark_proposal_committed(&proposal_id);
    state.emit_event(
        "ai_committed",
        serde_json::json!({
            "document_id": committed.document.meta.id,
            "revision": committed.document.document_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": committed.document,
        "audit_event": committed.audit_event,
        "version": version
    })))
}

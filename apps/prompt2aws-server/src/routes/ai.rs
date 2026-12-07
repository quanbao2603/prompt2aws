//! AI proposal, generation preview, redacted chat history, and approval-gated commit routes (`AGENTS.md` §7).

use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_ai::{AiProgressEvent, FnProgressSink, SemanticHealConfig};
use p2a_application::{
    summarize_prompt_for_chat, AiProposalPreview, ApplicationError, ChatHistoryTurn,
    CommitProposalRequest, GenerateTopologyRequest, PatchTopologyRequest, ResolveAiProviderRequest,
    ResolvedAiProvider,
};
use p2a_ports::ApprovalActor;
use p2a_schema::fingerprint_topology;
use serde::Deserialize;

use crate::dto::{
    AiCommitRequestDto, AiGenerateRequestDto, AiProposeRequestDto, ApiError, API_CONTRACT_VERSION,
};
use crate::routes::ai_long_spec::{
    enforce_prompt_admission, parse_spec_mode, persist_preview_if_long_spec, preview_response_json,
    resolve_proposal_for_commit,
};
use crate::routes::{doc_not_found_error, server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{
    append_chat_records, make_chat_record, next_chat_message_id, PendingChatMetadata, ServerState,
};

#[derive(Debug, Default, Deserialize)]
pub struct ListAiMessagesQuery {
    pub limit: Option<usize>,
}

pub(super) fn make_progress_sink(
    state: &Arc<ServerState>,
) -> FnProgressSink<impl Fn(AiProgressEvent) + Send + Sync> {
    let state_for_progress = Arc::clone(state);
    FnProgressSink(move |ev| {
        if let Ok(payload) = serde_json::to_value(ev) {
            state_for_progress.emit_event("ai_progress", payload);
        }
    })
}

fn summarize_preview_for_chat(preview: &AiProposalPreview) -> String {
    let raw = match &preview.diff {
        Some(diff) if !diff.patch_summary.trim().is_empty() => diff.patch_summary.clone(),
        _ => format!("AI proposal status: {:?}", preview.status),
    };
    p2a_application::redact_chat_text(&raw)
}

pub(super) fn resolve_provider(
    state: &ServerState,
    model_profile_id: Option<String>,
    provider: Option<String>,
    model: Option<String>,
) -> Result<ResolvedAiProvider, ApiError> {
    state
        .services
        .models
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id,
            provider,
            model,
            ..Default::default()
        })
        .map_err(ApiError::from_app)
}

pub async fn list_ai_messages_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ListAiMessagesQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let doc_id = id.clone();
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let messages =
        tokio::task::spawn_blocking(move || services.chat_history.list_messages(&doc_id, limit))
            .await
            .map_err(server_join_error)?
            .map_err(|err| ApiError::from_app(ApplicationError::Port(err)))?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": id,
        "messages": messages
    })))
}

pub async fn clear_ai_messages_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let doc_id = id.clone();
    let cleared =
        tokio::task::spawn_blocking(move || services.chat_history.clear_messages(&doc_id))
            .await
            .map_err(server_join_error)?
            .map_err(|err| ApiError::from_app(ApplicationError::Port(err)))?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": id,
        "cleared": cleared
    })))
}

pub async fn ai_propose_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AiProposeRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    enforce_prompt_admission(&req.prompt)?;
    let services = Arc::clone(&state.services);
    let doc_id = id.clone();
    let (doc, history_rows) = tokio::task::spawn_blocking(move || {
        let maybe_doc = services
            .workspace()
            .open_document(&doc_id)
            .map_err(ApiError::from_app)?;
        let Some(doc) = maybe_doc else {
            return Err(doc_not_found_error());
        };
        let history = services
            .chat_history
            .list_messages(&doc_id, 6)
            .map_err(|err| ApiError::from_app(ApplicationError::Port(err)))?;
        Ok((doc, history))
    })
    .await
    .map_err(server_join_error)??;

    let history_context: Vec<ChatHistoryTurn> = history_rows
        .into_iter()
        .map(|m| ChatHistoryTurn {
            role: m.role,
            content: m.content_redacted,
        })
        .collect();

    let image_attachments = req
        .image
        .map(|img| img.into_validated_port())
        .transpose()?
        .into_iter()
        .collect();
    let page_id = req.page_id.unwrap_or_else(|| {
        doc.pages
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "page_main".to_string())
    });

    let resolved = resolve_provider(&state, req.model_profile_id, req.provider, req.model)?;

    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-ai-{now}"));
    let user_prompt_redacted = summarize_prompt_for_chat(&req.prompt).summary_excerpt_redacted;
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
                history_context,
            },
            cancel_guard.flag(),
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    let (pid, mid, doc_id_chat) = (
        preview.provenance.proposal_id.clone(),
        preview.provenance.model_id.clone(),
        preview.provenance.document_id.clone(),
    );
    let user_msg = make_chat_record(
        next_chat_message_id()?,
        &doc_id_chat,
        "user",
        user_prompt_redacted,
        &pid,
        Some(&mid),
        now,
    );
    let asst_msg = make_chat_record(
        next_chat_message_id()?,
        &doc_id_chat,
        "assistant",
        summarize_preview_for_chat(&preview),
        &pid,
        Some(&mid),
        now,
    );
    let services_for_chat = Arc::clone(&state.services);
    tokio::task::spawn_blocking(move || {
        append_chat_records(&services_for_chat, &[user_msg, asst_msg])
    })
    .await
    .map_err(server_join_error)??;

    let resp = preview_response_json(&preview, &doc_id_chat, None);
    state.cache_and_sign_proposal(preview, now, None);
    Ok(Json(resp))
}

/// `POST /api/v1/documents/generate` — Generates a brand-new architecture preview from natural language (never auto-commits).
pub async fn ai_generate_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<AiGenerateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    enforce_prompt_admission(&req.prompt)?;
    let spec_mode = parse_spec_mode(req.spec_mode.as_deref())?;
    let image_attachments = req
        .image
        .map(|img| img.into_validated_port())
        .transpose()?
        .into_iter()
        .collect();

    let resolved = resolve_provider(&state, req.model_profile_id, req.provider, req.model)?;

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
    let chat_summary = summarize_prompt_for_chat(&req.prompt);
    let user_prompt_redacted = chat_summary.summary_excerpt_redacted;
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
                spec_mode,
                max_pages: req.max_pages,
                prompt_source_digest: Some(chat_summary.prompt_source_digest),
                ..Default::default()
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

    let pending_chat = PendingChatMetadata {
        user_prompt_redacted,
        assistant_summary_redacted: summarize_preview_for_chat(&preview),
        model_id: Some(preview.provenance.model_id.clone()),
        user_created_at: now,
    };

    let resp = preview_response_json(&preview, &doc_id, Some(topo_fp));
    let services_for_run = Arc::clone(&state.services);
    let preview_for_run = preview.clone();
    tokio::task::spawn_blocking(move || {
        persist_preview_if_long_spec(&services_for_run, &preview_for_run)
    })
    .await
    .map_err(server_join_error)??;
    state.cache_and_sign_proposal(preview, now, Some(pending_chat));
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

    let proposal_id = req.proposal_id.clone();
    let now = unix_now_secs();
    let (cached_preview, cached_token, pending_chat, is_long_spec_run) =
        resolve_proposal_for_commit(&state, &id, &proposal_id, now).await?;

    let effective_token = req.approval_token.or(cached_token);
    let proposal_id_for_chat = proposal_id.clone();
    let user_msg_id = next_chat_message_id()?;
    let assistant_msg_id = next_chat_message_id()?;
    let services = Arc::clone(&state.services);
    let (committed, version) = tokio::task::spawn_blocking(move || {
        let (committed, version) = if is_long_spec_run {
            services
                .runtime_runs
                .commit_long_spec_preview(
                    &id,
                    &proposal_id_for_chat,
                    &CommitProposalRequest {
                        expected_document_revision: req.expected_document_revision,
                        expected_topology_fingerprint: req.expected_topology_fingerprint,
                        actor: ApprovalActor::WebUser,
                        approval_token: effective_token,
                        now_epoch_secs: now,
                    },
                )
                .map_err(ApiError::from_app)?
        } else {
            services
                .commit_approved_proposal(
                    &id,
                    &cached_preview,
                    req.expected_document_revision,
                    req.expected_topology_fingerprint,
                    ApprovalActor::WebUser,
                    effective_token,
                    now,
                )
                .map_err(ApiError::from_app)?
        };

        let doc_id = committed.document.meta.id.clone();
        let rev = committed.document.document_revision;
        if let Some(chat_meta) = pending_chat {
            let asst_text = format!(
                "{} — Committed revision {rev}.",
                chat_meta.assistant_summary_redacted
            );
            let records = [
                make_chat_record(
                    user_msg_id,
                    &doc_id,
                    "user",
                    chat_meta.user_prompt_redacted,
                    &proposal_id_for_chat,
                    chat_meta.model_id.as_deref(),
                    chat_meta.user_created_at,
                ),
                make_chat_record(
                    assistant_msg_id,
                    &doc_id,
                    "assistant",
                    asst_text,
                    &proposal_id_for_chat,
                    chat_meta.model_id.as_deref(),
                    now,
                ),
            ];
            append_chat_records(&services, &records)?;
        } else {
            let commit_note = make_chat_record(
                assistant_msg_id,
                &doc_id,
                "assistant",
                format!("Committed proposal {proposal_id_for_chat} (revision {rev})."),
                &proposal_id_for_chat,
                Some(&committed.audit_event.model_id),
                now,
            );
            append_chat_records(&services, &[commit_note])?;
        }

        Ok::<_, ApiError>((committed, version))
    })
    .await
    .map_err(server_join_error)??;

    // Only remove from pending cache and record replay tombstone AFTER commit succeeds.
    state.mark_proposal_committed(&proposal_id);
    state.record_internal_doc_revision(
        &committed.document.meta.id,
        committed.document.document_revision,
    );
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

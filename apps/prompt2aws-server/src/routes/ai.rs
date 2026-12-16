//! AI proposal, generation preview, redacted chat history, and approval-gated commit routes (`AGENTS.md` §7).

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_ai::{AiEgressPolicy, AiProgressEvent, FnProgressSink, SemanticHealConfig};
use p2a_application::{
    summarize_prompt_for_chat, ChatHistoryTurn, CommitApprovedProposalInput, CommitProposalRequest,
    GenerateTopologyRequest, NewChatTurn, PatchTopologyRequest, ResolveAiProviderRequest,
    ResolvedAiProvider,
};
use p2a_ports::ApprovalActor;
use p2a_schema::fingerprint_topology;
use serde::Deserialize;

use crate::dto::{
    AiCommitRequestDto, AiGenerateRequestDto, AiProposeRequestDto, ApiError, API_CONTRACT_VERSION,
};
use crate::routes::ai_long_spec::{
    append_chat_pair_sync, enforce_prompt_admission, parse_spec_mode, persist_preview_if_long_spec,
    preview_response_json, resolve_proposal_for_commit, summarize_preview_for_chat, ChatTurnPair,
};
use crate::routes::{doc_not_found_error, server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, PendingChatMetadata, ProposalCacheState, SseEventHub};

#[derive(Debug, Default, Deserialize)]
pub struct ListAiMessagesQuery {
    pub limit: Option<usize>,
}

pub(super) fn make_progress_sink(
    sse_hub: &SseEventHub,
) -> FnProgressSink<impl Fn(AiProgressEvent) + Send + Sync> {
    let hub = sse_hub.clone();
    FnProgressSink(move |ev| {
        if let Ok(payload) = serde_json::to_value(ev) {
            hub.emit_event("ai_progress", payload);
        }
    })
}

pub(super) fn resolve_provider(
    app: &AppFacadeState,
    model_profile_id: Option<String>,
    provider: Option<String>,
    model: Option<String>,
) -> Result<ResolvedAiProvider, ApiError> {
    app.ai_architect()
        .resolve_provider(ResolveAiProviderRequest {
            model_profile_id,
            provider,
            model,
            ..Default::default()
        })
        .map_err(ApiError::from_app)
}

pub async fn list_ai_messages_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ListAiMessagesQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let doc_id = id.clone();
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let messages = tokio::task::spawn_blocking(move || {
        services.ai_architect().list_chat_messages(&doc_id, limit)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": id,
        "messages": messages
    })))
}

pub async fn clear_ai_messages_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let doc_id = id.clone();
    let cleared =
        tokio::task::spawn_blocking(move || services.ai_architect().clear_chat_messages(&doc_id))
            .await
            .map_err(server_join_error)?
            .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": id,
        "cleared": cleared
    })))
}

pub async fn ai_propose_handler(
    State(app): State<AppFacadeState>,
    State(proposal_cache): State<ProposalCacheState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AiProposeRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    enforce_prompt_admission(&req.prompt)?;
    let services = app.services_arc();
    let doc_id = id.clone();
    let (doc, history_rows) = tokio::task::spawn_blocking(move || {
        let maybe_doc = services
            .document_queries()
            .get_document(&doc_id)
            .map_err(ApiError::from_app)?;
        let Some(doc) = maybe_doc else {
            return Err(doc_not_found_error());
        };
        let history = services
            .ai_architect()
            .list_chat_messages(&doc_id, 6)
            .map_err(ApiError::from_app)?;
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

    let resolved = resolve_provider(&app, req.model_profile_id, req.provider, req.model)?;

    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-ai-{now}"));
    let user_prompt_redacted = summarize_prompt_for_chat(&req.prompt).summary_excerpt_redacted;
    let progress_sink = make_progress_sink(&sse_hub);
    let cancel_guard = CancelOnDrop::new();

    let preview = app
        .ai_architect()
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
                    max_output_tokens: resolved.max_output_tokens.unwrap_or(4096),
                    model: resolved.effective_model,
                    egress_policy: AiEgressPolicy::unbounded_tokens(),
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
    let services_for_chat = app.services_arc();
    let doc_id_for_chat = doc_id_chat.clone();
    let assistant_summary = summarize_preview_for_chat(&preview);
    tokio::task::spawn_blocking(move || {
        append_chat_pair_sync(
            &services_for_chat,
            ChatTurnPair {
                doc_id: &doc_id_for_chat,
                proposal_id: &pid,
                model_id: Some(&mid),
                user_prompt: user_prompt_redacted,
                user_created_at: now,
                assistant_summary,
                assistant_created_at: now,
            },
        )
    })
    .await
    .map_err(server_join_error)??;

    let resp = preview_response_json(&preview, &doc_id_chat, None);
    proposal_cache.cache_and_sign_proposal(&app.ai_architect(), preview, now, None);
    Ok(Json(resp))
}

/// `POST /api/v1/documents/generate` — Generates a brand-new architecture preview from natural language (never auto-commits).
pub async fn ai_generate_handler(
    State(app): State<AppFacadeState>,
    State(proposal_cache): State<ProposalCacheState>,
    State(sse_hub): State<SseEventHub>,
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

    let resolved = resolve_provider(&app, req.model_profile_id, req.provider, req.model)?;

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
    let progress_sink = make_progress_sink(&sse_hub);
    let cancel_guard = CancelOnDrop::new();

    let preview = app
        .ai_architect()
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
                    max_output_tokens: resolved.max_output_tokens.unwrap_or(4096),
                    model: resolved.effective_model,
                    egress_policy: AiEgressPolicy::unbounded_tokens(),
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
    let services_for_run = app.services_arc();
    let preview_for_run = preview.clone();
    tokio::task::spawn_blocking(move || {
        persist_preview_if_long_spec(&services_for_run, &preview_for_run)
    })
    .await
    .map_err(server_join_error)??;
    proposal_cache.cache_and_sign_proposal(&app.ai_architect(), preview, now, Some(pending_chat));
    Ok(Json(resp))
}

pub async fn ai_commit_handler(
    State(app): State<AppFacadeState>,
    State(proposal_cache): State<ProposalCacheState>,
    State(sse_hub): State<SseEventHub>,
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
    if proposal_cache.is_proposal_committed(&req.proposal_id) {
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
        resolve_proposal_for_commit(&app, &proposal_cache, &id, &proposal_id, now).await?;

    let effective_token = req.approval_token.or(cached_token);
    let proposal_id_for_chat = proposal_id.clone();
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let (committed, version) = tokio::task::spawn_blocking(move || {
        let (committed, version) = if is_long_spec_run {
            services
                .ai_architect()
                .long_spec_runs()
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
                .ai_architect()
                .commit_approved_proposal(CommitApprovedProposalInput {
                    document_id: &id,
                    preview: &cached_preview,
                    expected_revision: req.expected_document_revision,
                    expected_topology_fingerprint: req.expected_topology_fingerprint,
                    actor: ApprovalActor::WebUser,
                    approval_token: effective_token,
                    now_epoch_secs: now,
                })
                .map_err(ApiError::from_app)?
        };

        let doc_id = committed.document.meta.id.clone();
        let rev = committed.document.document_revision;
        sse_blocking.record_internal_doc_revision(&doc_id, rev);
        if let Some(chat_meta) = pending_chat {
            let asst_text = format!(
                "{} — Committed revision {rev}.",
                chat_meta.assistant_summary_redacted
            );
            append_chat_pair_sync(
                &services,
                ChatTurnPair {
                    doc_id: &doc_id,
                    proposal_id: &proposal_id_for_chat,
                    model_id: chat_meta.model_id.as_deref(),
                    user_prompt: chat_meta.user_prompt_redacted,
                    user_created_at: chat_meta.user_created_at,
                    assistant_summary: asst_text,
                    assistant_created_at: now,
                },
            )?;
        } else {
            let turns = [NewChatTurn {
                role: "assistant".to_string(),
                content: format!("Committed proposal {proposal_id_for_chat} (revision {rev})."),
                created_at: now,
            }];
            services
                .ai_architect()
                .append_chat_turns(
                    &doc_id,
                    Some(&proposal_id_for_chat),
                    Some(&committed.audit_event.model_id),
                    &turns,
                )
                .map_err(ApiError::from_app)?;
        }

        Ok::<_, ApiError>((committed, version))
    })
    .await
    .map_err(server_join_error)??;

    // Only remove from pending cache and record replay tombstone AFTER commit succeeds.
    proposal_cache.mark_proposal_committed(&proposal_id);
    sse_hub.emit_event(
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

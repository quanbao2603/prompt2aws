//! AI proposal, generation preview, and approval-gated commit routes (`AGENTS.md` §7).

use axum::extract::{Path as AxumPath, State};
use axum::Json;
use p2a_ai::{AiEgressPolicy, SemanticHealConfig};
use p2a_application::{
    filter_build_chat_history, parse_explicit_build_intent, summarize_prompt_for_chat,
    PatchTopologyRequest, ResolveBuildIntentRequest, ResolvedBuildIntent,
};
use p2a_ports::ApprovalActor;

use super::long_spec::{
    append_chat_pair_sync, enforce_prompt_admission, parse_spec_mode, preview_response_json,
    summarize_preview_for_chat, ChatTurnPair,
};
use crate::dto::{AiGenerateRequestDto, AiProposeRequestDto, ApiError};
use crate::runtime_support::{
    doc_not_found_error, make_progress_sink, resolve_provider, server_join_error, unix_now_secs,
    CancelOnDrop,
};
use crate::state::{AppFacadeState, ProposalCacheState, SseEventHub};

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

    let history_context = filter_build_chat_history(history_rows);
    let image_attachments: Vec<p2a_ports::AiImageAttachment> = req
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
    let selection: p2a_schema::AiSelection = req.selection.into();
    let cancel_guard = CancelOnDrop::new();

    let resolution = match parse_explicit_build_intent(req.intent.as_deref()) {
        Some(explicit) => explicit,
        None => app
            .ai_architect()
            .resolve_build_intent(
                resolved.provider.as_ref(),
                &ResolveBuildIntentRequest {
                    doc: &doc,
                    page_id: &page_id,
                    user_prompt: &req.prompt,
                    selection: &selection,
                    has_images: !image_attachments.is_empty(),
                    model: resolved.effective_model.clone(),
                    request_id: &request_id,
                },
                cancel_guard.flag(),
            )
            .await
            .map_err(ApiError::from_app)?,
    };

    let is_new = matches!(
        resolution.intent,
        ResolvedBuildIntent::GenerateNew | ResolvedBuildIntent::GenerateIntoEmptyDoc
    );
    super::build::emit_intent_progress(
        &sse_hub,
        &request_id,
        resolved.provider.provider_id(),
        is_new,
    );

    if resolution.intent == ResolvedBuildIntent::GenerateNew {
        let resp = super::build::run_auto_generate_from_propose(
            &app,
            &proposal_cache,
            &sse_hub,
            cancel_guard.flag(),
            super::build::AutoGenerateArgs {
                prompt: req.prompt,
                request_id,
                resolved,
                image_attachments,
                max_heal_rounds: req.max_heal_rounds,
                now,
                intent_reason: resolution.reason,
            },
        )
        .await?;
        return Ok(Json(resp));
    }

    let user_prompt_redacted = summarize_prompt_for_chat(&req.prompt).summary_excerpt_redacted;
    let progress_sink = make_progress_sink(&sse_hub);

    let preview = app
        .ai_architect()
        .patch_topology_with_progress(
            resolved.provider.as_ref(),
            &doc,
            &PatchTopologyRequest {
                page_id,
                user_prompt: req.prompt,
                selection,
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

    let mut resp = preview_response_json(&preview, &doc_id_chat, None);
    let resolved_label = if resolution.intent == ResolvedBuildIntent::GenerateIntoEmptyDoc {
        "generate"
    } else {
        "patch"
    };
    super::build::attach_resolved_intent(&mut resp, resolved_label, resolution.reason);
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
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("web-gen-{now}"));
    let cancel_guard = CancelOnDrop::new();
    let resp = super::build::execute_generate_preview(
        &app,
        &proposal_cache,
        &sse_hub,
        cancel_guard.flag(),
        super::build::GeneratePreviewRequest {
            document_id: doc_id,
            document_title: req.document_title.filter(|s| !s.trim().is_empty()),
            prompt: req.prompt,
            request_id,
            resolved,
            image_attachments,
            max_heal_rounds: req.max_heal_rounds,
            spec_mode,
            max_pages: req.max_pages,
            now,
            intent_reason: "explicit_generate",
        },
    )
    .await?;
    Ok(Json(resp))
}

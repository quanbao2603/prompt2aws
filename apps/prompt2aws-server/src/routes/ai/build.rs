//! Auto-intent dispatch helpers and shared generate-preview execution for unified `AI Architect` proposals.

use p2a_ai::{AiEgressPolicy, AiProgressStage, SemanticHealConfig};
use p2a_application::{
    summarize_prompt_for_chat, GenerateTopologyRequest, LongSpecMode, ResolvedAiProvider,
};
use p2a_ports::{AiImageAttachment, ApprovalActor, AtomicCancelFlag};

use super::long_spec::{
    persist_preview_if_long_spec, preview_response_json, summarize_preview_for_chat,
};
use crate::dto::ApiError;
use crate::runtime_support::make_progress_sink;
use crate::runtime_support::server_join_error;
use crate::state::{AppFacadeState, PendingChatMetadata, ProposalCacheState, SseEventHub};

/// Attaches the resolved build intent (`"generate"` or `"patch"`) and reason onto a proposal DTO.
pub(super) fn attach_resolved_intent(
    resp: &mut serde_json::Value,
    resolved_intent: &str,
    intent_reason: &str,
) {
    resp["resolved_intent"] = serde_json::json!(resolved_intent);
    resp["intent_reason"] = serde_json::json!(intent_reason);
}

/// Emits a concise SSE `ai_progress` event showing which intent the router selected.
pub(super) fn emit_intent_progress(
    sse_hub: &SseEventHub,
    request_id: &str,
    provider_id: &str,
    is_new: bool,
) {
    let message = if is_new {
        "Auto-detected: New architecture"
    } else {
        "Auto-detected: Extend existing architecture"
    };
    sse_hub.emit_event(
        "ai_progress",
        serde_json::json!({
            "request_id": request_id,
            "provider": provider_id,
            "stage": AiProgressStage::AnalyzingSpec,
            "round": 0,
            "max_rounds": 0,
            "message": message
        }),
    );
}

fn derive_generated_title(redacted_prompt: &str) -> String {
    let first_line = redacted_prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .trim_start_matches(['#', '-', '*', ' '])
        .trim();
    if first_line.is_empty() {
        return "AI Generated AWS Architecture".to_string();
    }
    let truncated: String = first_line.chars().take(56).collect();
    let trimmed = truncated.trim();
    if trimmed.is_empty() {
        "AI Generated AWS Architecture".to_string()
    } else if first_line.chars().count() > 56 {
        format!("{trimmed}…")
    } else {
        trimmed.to_string()
    }
}

pub(super) struct GeneratePreviewRequest {
    pub document_id: String,
    pub document_title: Option<String>,
    pub prompt: String,
    pub request_id: String,
    pub resolved: ResolvedAiProvider,
    pub image_attachments: Vec<AiImageAttachment>,
    pub max_heal_rounds: Option<u8>,
    pub spec_mode: LongSpecMode,
    pub max_pages: Option<u8>,
    pub now: u64,
    pub intent_reason: &'static str,
}

pub(super) struct AutoGenerateArgs {
    pub prompt: String,
    pub request_id: String,
    pub resolved: ResolvedAiProvider,
    pub image_attachments: Vec<AiImageAttachment>,
    pub max_heal_rounds: Option<u8>,
    pub now: u64,
    pub intent_reason: &'static str,
}

/// Executes a standalone `GenerateTopology` preview, persists long-spec runs, and caches the signed proposal.
pub(super) async fn execute_generate_preview(
    app: &AppFacadeState,
    proposal_cache: &ProposalCacheState,
    sse_hub: &SseEventHub,
    cancel_flag: &AtomicCancelFlag,
    args: GeneratePreviewRequest,
) -> Result<serde_json::Value, ApiError> {
    let chat_summary = summarize_prompt_for_chat(&args.prompt);
    let doc_title = args
        .document_title
        .unwrap_or_else(|| derive_generated_title(&chat_summary.summary_excerpt_redacted));
    let user_prompt_redacted = chat_summary.summary_excerpt_redacted;
    let progress_sink = make_progress_sink(sse_hub);

    let preview = app
        .ai_architect()
        .generate_topology_with_progress(
            args.resolved.provider.as_ref(),
            &GenerateTopologyRequest {
                document_id: args.document_id.clone(),
                document_title: doc_title,
                page_id: "page_main".to_string(),
                page_name: "Main Architecture".to_string(),
                user_prompt: args.prompt,
                request_id: args.request_id,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: args.now,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: args.max_heal_rounds.unwrap_or(3).clamp(1, 5),
                    max_output_tokens: args.resolved.max_output_tokens.unwrap_or(4096),
                    model: args.resolved.effective_model,
                    egress_policy: AiEgressPolicy::unbounded_tokens(),
                    image_attachments: args.image_attachments,
                    ..Default::default()
                },
                layout_options: Default::default(),
                spec_mode: args.spec_mode,
                max_pages: args.max_pages,
                prompt_source_digest: Some(chat_summary.prompt_source_digest),
                ..Default::default()
            },
            cancel_flag,
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    let topo_fp = preview
        .proposed_document
        .as_ref()
        .and_then(|d| p2a_schema::fingerprint_topology(d).ok());
    let pending_chat = PendingChatMetadata {
        user_prompt_redacted,
        assistant_summary_redacted: summarize_preview_for_chat(&preview),
        model_id: Some(preview.provenance.model_id.clone()),
        user_created_at: args.now,
    };

    let mut resp = preview_response_json(&preview, &args.document_id, Some(topo_fp));
    attach_resolved_intent(&mut resp, "generate", args.intent_reason);

    let services_for_run = app.services_arc();
    let preview_for_run = preview.clone();
    tokio::task::spawn_blocking(move || {
        persist_preview_if_long_spec(&services_for_run, &preview_for_run)
    })
    .await
    .map_err(server_join_error)??;
    proposal_cache.cache_and_sign_proposal(
        &app.ai_architect(),
        preview,
        args.now,
        Some(pending_chat),
    );
    let _ = cancel_flag;
    Ok(resp)
}

/// Executes a standalone `GenerateNew` preview when `ai_propose_handler` auto-routes away
/// from patching the currently open diagram.
pub(super) async fn run_auto_generate_from_propose(
    app: &AppFacadeState,
    proposal_cache: &ProposalCacheState,
    sse_hub: &SseEventHub,
    cancel_flag: &AtomicCancelFlag,
    args: AutoGenerateArgs,
) -> Result<serde_json::Value, ApiError> {
    let doc_id = format!("ai_arch_{}", args.now % 1_000_000);
    execute_generate_preview(
        app,
        proposal_cache,
        sse_hub,
        cancel_flag,
        GeneratePreviewRequest {
            document_id: doc_id,
            document_title: None,
            prompt: args.prompt,
            request_id: args.request_id,
            resolved: args.resolved,
            image_attachments: args.image_attachments,
            max_heal_rounds: args.max_heal_rounds,
            spec_mode: LongSpecMode::Auto,
            max_pages: None,
            now: args.now,
            intent_reason: args.intent_reason,
        },
    )
    .await
}

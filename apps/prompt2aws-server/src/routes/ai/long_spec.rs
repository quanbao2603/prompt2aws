//! Long-spec admission, durable `runtime_runs` persistence, and restart-safe commit helpers
//! for `prompt2aws-server` (`Wave B7-3` & `B7-C07`).

use axum::http::StatusCode;
use p2a_ai::{MAX_INPUT_BYTES, MAX_INPUT_CHARS};
use p2a_application::{AiProposalPreview, AppServices, LongSpecMode, NewChatTurn};
use p2a_ports::ApprovalToken;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::server_join_error;
use crate::state::{AppFacadeState, PendingChatMetadata, ProposalCacheState};

pub(super) fn preview_response_json(
    preview: &AiProposalPreview,
    document_id: &str,
    topo_fp: Option<Option<String>>,
) -> serde_json::Value {
    let mut obj = serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposal_id": preview.provenance.proposal_id,
        "document_id": document_id,
        "status": preview.status,
        "provenance": preview.provenance,
        "rounds_used": preview.rounds_used,
        "traces": preview.traces,
        "diff": preview.diff,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "preview_layout": preview.layout_preview,
        "page_layouts": preview.page_layouts,
        "requires_approval": preview.requires_approval,
        "committed": false
    });
    if let Some(ref bp) = preview.blueprint {
        obj["blueprint"] = serde_json::json!(bp);
    }
    if let Some(ref cov) = preview.coverage_report {
        obj["coverage_report"] = serde_json::json!(cov);
    }
    if let Some(ref lsp) = preview.long_spec_provenance {
        obj["long_spec_provenance"] = serde_json::json!(lsp);
    }
    if let Some(fp) = topo_fp {
        obj["proposed_topology_fingerprint"] = serde_json::json!(fp);
        obj["layout_preview"] = serde_json::json!(preview.layout_preview);
    }
    obj
}

pub(super) fn parse_spec_mode(raw: Option<&str>) -> Result<LongSpecMode, ApiError> {
    match raw.unwrap_or("auto").trim().to_ascii_lowercase().as_str() {
        "" | "auto" => Ok(LongSpecMode::Auto),
        "standard" => Ok(LongSpecMode::Standard),
        "single_page" | "single-page" => Ok(LongSpecMode::SinglePage),
        "multi_page" | "multi-page" => Ok(LongSpecMode::MultiPage),
        other => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_SPEC_MODE",
            format!(
                "unsupported spec_mode '{other}' (expected auto|standard|single_page|multi_page)"
            ),
            false,
        )),
    }
}

pub(super) fn enforce_prompt_admission(prompt: &str) -> Result<(), ApiError> {
    if prompt.len() > MAX_INPUT_BYTES {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INPUT_TOO_LARGE",
            format!("prompt exceeds maximum {MAX_INPUT_BYTES} bytes"),
            false,
        ));
    }
    let chars = prompt.chars().count();
    if chars > MAX_INPUT_CHARS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INPUT_TOO_LARGE",
            format!("prompt exceeds maximum {MAX_INPUT_CHARS} characters"),
            false,
        ));
    }
    Ok(())
}

pub(super) fn is_long_spec_preview(preview: &AiProposalPreview) -> bool {
    preview.blueprint.is_some()
        || preview.long_spec_provenance.is_some()
        || preview
            .proposed_document
            .as_ref()
            .is_some_and(|d| d.pages.len() > 1)
}

pub(super) fn persist_preview_if_long_spec(
    services: &AppServices,
    preview: &AiProposalPreview,
) -> Result<(), ApiError> {
    if is_long_spec_preview(preview) {
        services
            .ai_architect()
            .long_spec_runs()
            .save_long_spec_preview(preview)
            .map_err(ApiError::from_app)?;
    }
    Ok(())
}

pub(super) async fn resolve_proposal_for_commit(
    app: &AppFacadeState,
    proposal_cache: &ProposalCacheState,
    doc_id: &str,
    proposal_id: &str,
    now: u64,
) -> Result<
    (
        AiProposalPreview,
        Option<ApprovalToken>,
        Option<PendingChatMetadata>,
        bool,
    ),
    ApiError,
> {
    if let Some(cached) = proposal_cache.get_proposal(proposal_id) {
        let from_run = is_long_spec_preview(&cached.preview);
        return Ok((cached.preview, cached.token, cached.pending_chat, from_run));
    }
    let services = app.services_arc();
    let pid = proposal_id.to_string();
    let did = doc_id.to_string();
    let preview = tokio::task::spawn_blocking(move || {
        services
            .ai_architect()
            .long_spec_runs()
            .load_long_spec_preview(&pid, &did, now)
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(server_join_error)??;
    Ok((preview, None, None, true))
}

pub(super) fn summarize_preview_for_chat(preview: &AiProposalPreview) -> String {
    let raw = match &preview.diff {
        Some(diff) if !diff.patch_summary.trim().is_empty() => diff.patch_summary.clone(),
        _ => format!("AI proposal status: {:?}", preview.status),
    };
    p2a_application::redact_chat_text(&raw)
}

pub(super) struct ChatTurnPair<'a> {
    pub doc_id: &'a str,
    pub proposal_id: &'a str,
    pub model_id: Option<&'a str>,
    pub user_prompt: String,
    pub user_created_at: u64,
    pub assistant_summary: String,
    pub assistant_created_at: u64,
}

pub(super) fn append_chat_pair_sync(
    services: &AppServices,
    pair: ChatTurnPair<'_>,
) -> Result<(), ApiError> {
    let turns = [
        NewChatTurn {
            role: "user".to_string(),
            content: pair.user_prompt,
            created_at: pair.user_created_at,
        },
        NewChatTurn {
            role: "assistant".to_string(),
            content: pair.assistant_summary,
            created_at: pair.assistant_created_at,
        },
    ];
    services
        .ai_architect()
        .append_chat_turns(pair.doc_id, Some(pair.proposal_id), pair.model_id, &turns)
        .map_err(ApiError::from_app)
}

//! Approval-gated AI proposal commit route (`POST /api/v1/documents/{id}/ai/commit`).

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{CommitApprovedProposalInput, CommitProposalRequest, NewChatTurn};
use p2a_ports::ApprovalActor;

use super::long_spec::{append_chat_pair_sync, resolve_proposal_for_commit, ChatTurnPair};
use crate::dto::{AiCommitRequestDto, ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, unix_now_secs};
use crate::state::{AppFacadeState, ProposalCacheState, SseEventHub};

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

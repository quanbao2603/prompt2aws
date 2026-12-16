//! AI ask, AI surgical edit proposal, and sanitized model profile MCP handlers (`MCP-4`).

use p2a_ai::{
    AiEgressPolicy, AiProgressSink, SemanticHealConfig, SemanticHealStatus, MAX_INPUT_BYTES,
    MAX_INPUT_CHARS,
};
use p2a_application::{
    AiArchitectFacade, AskArchitectureRequest, AuthModelFacade, DocumentQueries,
    PatchTopologyRequest, ProposalSubtype, ProposalWorkflowFacade, ResolveAiProviderRequest,
    MAX_ASK_CONTEXT_BYTES, MAX_ASK_PROMPT_BYTES,
};
use p2a_ports::{ApprovalActor, CancellationCheck};
use p2a_schema::{fingerprint_topology, AiSelection};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use crate::handlers::ai_proposals::{
    persist_typed_proposal_record, ProposalPersistenceDeps, TypedProposalRecordInput,
};
use crate::handlers::documents::open_document_or_not_found;
use crate::protocol::budget::{sanitize_model_url, whitelist_provenance};
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpEntropyHandle;
use crate::tools::{AskArchitectureArgs, ListModelProfilesArgs, ProposeAiEditArgs};

/// Narrow dependencies for `p2a_propose_ai_edit` (`S4-2`).
pub(crate) struct ProposeAiEditDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub proposals: ProposalWorkflowFacade<'a>,
    pub ai_architect: AiArchitectFacade<'a>,
    pub policy_guard: &'a McpPolicyGuard,
    pub nonce_source: &'a McpEntropyHandle,
    pub actor: &'a ApprovalActor,
}

pub(crate) async fn ask_architecture(
    queries: &DocumentQueries<'_>,
    ai_architect: &AiArchitectFacade<'_>,
    actor: &ApprovalActor,
    args: AskArchitectureArgs,
    cancel: &dyn CancellationCheck,
    progress: &dyn AiProgressSink,
) -> Result<Value, ToolExecError> {
    if cancel.is_cancelled() {
        return Err(ToolExecError::cancelled());
    }
    if args.question.trim().is_empty() {
        return Err(ToolExecError::invalid_input(
            "EMPTY_QUESTION",
            "question must not be empty",
        ));
    }
    if args.question.len() > MAX_ASK_PROMPT_BYTES {
        return Err(ToolExecError::invalid_input(
            "INPUT_TOO_LARGE",
            format!("question exceeds maximum {MAX_ASK_PROMPT_BYTES} bytes"),
        ));
    }
    if let Some(explicit) = args.max_output_tokens {
        if !(512..=16_384).contains(&explicit) {
            return Err(ToolExecError::invalid_input(
                "INVALID_MAX_OUTPUT_TOKENS",
                format!("max_output_tokens must be within 512..=16384 (got {explicit})"),
            ));
        }
    }
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let resolved = ai_architect
        .resolve_provider(ResolveAiProviderRequest {
            model_profile_id: args.model_profile_id,
            provider: args.provider,
            model: args.model,
            ..Default::default()
        })
        .map_err(ToolExecError::from_app_err)?;
    let req_id = format!("mcp_ask_{}", unix_now_secs());
    let resp = ai_architect
        .ask_architecture_question_with_progress(
            resolved.provider.as_ref(),
            &doc,
            &AskArchitectureRequest {
                document_id: doc.meta.id.clone(),
                page_id: args.page_id,
                question: args.question,
                selected_nodes: args.selected_nodes,
                selected_containers: args.selected_containers,
                request_id: req_id,
                actor: actor.clone(),
                model_profile_id: None,
                provider: None,
                model: resolved.effective_model,
                max_output_tokens: args
                    .max_output_tokens
                    .or(resolved.max_output_tokens)
                    .unwrap_or(2048)
                    .clamp(512, 16_384),
                max_context_bytes: args
                    .max_context_bytes
                    .unwrap_or(MAX_ASK_CONTEXT_BYTES)
                    .clamp(1024, MAX_ASK_CONTEXT_BYTES),
            },
            cancel,
            progress,
            None,
        )
        .await
        .map_err(ToolExecError::from_app_err)?;

    let (redacted_answer, _) = Redactor::new().redact_text(&resp.answer_markdown);
    Ok(json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "request_id": resp.request_id,
        "provider_id": resp.provider_id,
        "model_id": resp.model_id,
        "answer_markdown": redacted_answer,
        "prompt_redactions": resp.prompt_redactions,
        "usage": resp.usage,
        "read_only": true
    }))
}

pub(crate) async fn propose_ai_edit(
    deps: ProposeAiEditDeps<'_>,
    args: ProposeAiEditArgs,
    cancel: &dyn CancellationCheck,
    progress: &dyn AiProgressSink,
) -> Result<Value, ToolExecError> {
    if cancel.is_cancelled() {
        return Err(ToolExecError::cancelled());
    }
    if args.prompt.trim().is_empty() {
        return Err(ToolExecError::invalid_input(
            "EMPTY_PROMPT",
            "edit prompt must not be empty",
        ));
    }
    if args.prompt.len() > MAX_INPUT_BYTES || args.prompt.chars().count() > MAX_INPUT_CHARS {
        return Err(ToolExecError::invalid_input(
            "INPUT_TOO_LARGE",
            format!("prompt exceeds {MAX_INPUT_BYTES} bytes / {MAX_INPUT_CHARS} chars"),
        ));
    }

    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    let page = match args.page_id.as_deref() {
        Some(pid) => doc.pages.iter().find(|p| p.id == pid),
        None => doc.pages.first(),
    }
    .ok_or_else(|| {
        let page_ids: Vec<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
        ToolExecError::not_found("PAGE_NOT_FOUND", "target page not found").with_recovery(
            "Target page_id does not exist on this document. Pick one of available_page_ids or call p2a_list_pages.",
            Some("p2a_list_pages"),
            Some(json!({
                "document_id": doc.meta.id,
                "available_page_ids": page_ids
            })),
        )
    })?;
    let resolved = deps
        .ai_architect
        .resolve_provider(ResolveAiProviderRequest {
            model_profile_id: args.model_profile_id,
            provider: args.provider,
            model: args.model,
            ..Default::default()
        })
        .map_err(ToolExecError::from_app_err)?;

    let now = unix_now_secs();
    let req_id = format!("mcp_edit_{now}");
    let mut heal_config = SemanticHealConfig {
        model: resolved.effective_model.clone(),
        max_output_tokens: resolved
            .max_output_tokens
            .unwrap_or_else(|| SemanticHealConfig::default().max_output_tokens),
        egress_policy: AiEgressPolicy::unbounded_tokens(),
        ..Default::default()
    };
    if let Some(rounds) = args.max_heal_rounds {
        heal_config.max_heal_rounds = rounds.clamp(1, 3);
    }

    let preview = deps
        .ai_architect
        .patch_topology_with_progress(
            resolved.provider.as_ref(),
            &doc,
            &PatchTopologyRequest {
                page_id: page.id.clone(),
                user_prompt: args.prompt,
                selection: AiSelection {
                    node_ids: args.selected_nodes,
                    container_ids: args.selected_containers,
                    edge_ids: Vec::new(),
                },
                request_id: req_id,
                actor: deps.actor.clone(),
                now_epoch_secs: now,
                ttl_secs: 900,
                heal_config,
                layout_options: Default::default(),
                history_context: Vec::new(),
            },
            cancel,
            progress,
        )
        .await
        .map_err(ToolExecError::from_app_err)?;

    let safe_prov = whitelist_provenance(json!(preview.provenance));
    let diff_val = serde_json::to_value(&preview.diff).unwrap_or(Value::Null);

    if preview.status == SemanticHealStatus::ReadyForApproval {
        if let Some(candidate) = preview.proposed_document {
            let topo_fp = fingerprint_topology(&doc)
                .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
            let summary_text = preview
                .diff
                .as_ref()
                .map(|d| d.patch_summary.as_str())
                .unwrap_or("AI surgical topology edit");
            let persist_deps = ProposalPersistenceDeps {
                proposals: deps.proposals,
                nonce_source: deps.nonce_source,
                actor: deps.actor,
            };
            let (proposal_id, expires_at) = persist_typed_proposal_record(
                &persist_deps,
                TypedProposalRecordInput {
                    subtype: ProposalSubtype::AiEdit,
                    is_pre_document_draft: false,
                    base_doc_id: &doc.meta.id,
                    base_rev: doc.document_revision,
                    base_fp: &topo_fp,
                    candidate,
                    diff_val: diff_val.clone(),
                    summary: summary_text,
                    now,
                },
            )?;
            deps.policy_guard.audit(
                deps.actor,
                Some(&doc.meta.id),
                "mcp_propose_ai_edit",
                "pending_approval",
                json!({ "proposal_id": proposal_id, "rounds_used": preview.rounds_used }),
                now,
            )?;
            let review_handoff = deps
                .policy_guard
                .build_review_handoff(Some(&doc.meta.id), &proposal_id);
            return Ok(json!({
                "status": "pending_approval",
                "committed": false,
                "requires_human_approval": true,
                "proposal_id": proposal_id,
                "proposal_subtype": "ai_edit",
                "state_revision": 0,
                "expires_at_epoch_secs": expires_at,
                "document_id": doc.meta.id,
                "page_id": page.id,
                "base_revision": doc.document_revision,
                "rounds_used": preview.rounds_used,
                "diff": diff_val,
                "validation_warnings": preview.validation.warnings().count(),
                "provenance": safe_prov,
                "review_handoff": review_handoff
            }));
        }
    }

    // Validation failure or Edit Gate conflict MUST NOT persist a committable pending proposal.
    Ok(json!({
        "status": "validation_failed",
        "committed": false,
        "requires_human_approval": false,
        "persisted": false,
        "document_id": doc.meta.id,
        "rounds_used": preview.rounds_used,
        "conflicts": preview.conflicts,
        "validation_issues": preview.validation.issues,
        "provenance": safe_prov
    }))
}

pub(crate) fn list_model_profiles(
    auth_model: &AuthModelFacade<'_>,
    _args: ListModelProfilesArgs,
) -> Result<Value, ToolExecError> {
    let profiles = auth_model
        .list_profiles()
        .map_err(ToolExecError::from_app_err)?;
    let byok = auth_model.byok_status();
    let safe_profiles: Vec<Value> = profiles
        .into_iter()
        .map(|p| {
            json!({
                "id": p.id,
                "provider_preset": p.provider_preset,
                "protocol": p.protocol,
                "model_id": p.model_id,
                "base_url": p.base_url.as_deref().map(sanitize_model_url),
                "configured": p.has_api_key,
                "storage_mode": p.storage_mode,
                "reasoning_effort": p.reasoning_effort,
                "max_output_tokens": p.max_output_tokens
            })
        })
        .collect();
    Ok(json!({
        "profiles": safe_profiles,
        "byok_readiness": {
            "providers": byok.providers,
            "openai_compatible_base_url": byok.openai_compatible_base_url.as_deref().map(sanitize_model_url)
        }
    }))
}

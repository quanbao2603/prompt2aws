//! Tool `p2a_generate_architecture_preview` for single- and multi-page PRD preview (`MCP-0`).
//!
//! Enforces bounded prompt limits, `AiEgressPolicy`, session `CancellationCheck`,
//! durable 15m `runtime_runs` persistence, `<= 256 KiB` final serialized frame target,
//! and zero exposure of raw prompt transcripts, geometry layouts, or approval secrets.

use p2a_ai::{
    AiEgressPolicy, AiProgressSink, SemanticHealConfig, SemanticHealStatus,
    DISTILL_DEFAULT_MAX_OUTPUT_TOKENS, MAX_INPUT_BYTES, MAX_INPUT_CHARS,
};
use p2a_application::{
    summarize_prompt_for_chat, AiProposalPreview, DistillSpecRequest, GenerateTopologyRequest,
    LongSpecMode, ResolveAiProviderRequest, LONG_SPEC_PREVIEW_RUN_KIND,
};
use p2a_ports::CancellationCheck;
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use crate::protocol::budget::{
    measure_tool_frame_bytes, whitelist_provenance, TARGET_PREVIEW_BYTES,
};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{DistillSpecArgs, GenerateArchitecturePreviewArgs, SpecModeArg};

pub const MAX_MCP_PREVIEW_JSON_BYTES: usize = TARGET_PREVIEW_BYTES;

impl McpExecutionContext {
    pub(crate) async fn tool_generate_architecture_preview_async(
        &self,
        args: GenerateArchitecturePreviewArgs,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<Value, ToolExecError> {
        if cancel.is_cancelled() {
            return Err(ToolExecError::cancelled());
        }
        if args.prompt.trim().is_empty() {
            return Err(ToolExecError::invalid_input(
                "EMPTY_PROMPT",
                "prompt must not be empty",
            ));
        }
        if args.prompt.len() > MAX_INPUT_BYTES || args.prompt.chars().count() > MAX_INPUT_CHARS {
            return Err(ToolExecError::invalid_input(
                "INPUT_TOO_LARGE",
                format!(
                    "INPUT_TOO_LARGE: prompt exceeds {MAX_INPUT_BYTES} bytes / {MAX_INPUT_CHARS} chars"
                ),
            ));
        }
        let spec_mode = match args.spec_mode.unwrap_or(SpecModeArg::Auto) {
            SpecModeArg::Auto => LongSpecMode::Auto,
            SpecModeArg::Standard => LongSpecMode::Standard,
            SpecModeArg::SinglePage => LongSpecMode::SinglePage,
            SpecModeArg::MultiPage => LongSpecMode::MultiPage,
        };
        let chat_summary = summarize_prompt_for_chat(&args.prompt);

        let resolved = self
            .shared
            .services
            .models
            .resolve_provider_for_request(ResolveAiProviderRequest {
                model_profile_id: args.model_profile_id,
                provider: args.provider,
                model: args.model,
                ..Default::default()
            })
            .map_err(ToolExecError::from_app_err)?;

        let now = unix_now_secs();
        let doc_id = args
            .document_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("mcp_arch_{}", now % 1_000_000));
        let doc_title = args
            .document_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "MCP Generated Architecture".to_string());
        let page_id = args
            .page_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "page_main".to_string());

        let req = GenerateTopologyRequest {
            document_id: doc_id.clone(),
            document_title: doc_title,
            page_id,
            page_name: "Main Architecture".to_string(),
            user_prompt: args.prompt,
            request_id: format!("mcp-gen-{now}"),
            actor: self.actor.clone(),
            now_epoch_secs: now,
            ttl_secs: 900,
            heal_config: SemanticHealConfig {
                model: resolved.effective_model,
                max_output_tokens: resolved
                    .max_output_tokens
                    .unwrap_or_else(|| SemanticHealConfig::default().max_output_tokens),
                egress_policy: AiEgressPolicy::unbounded_tokens(),
                ..Default::default()
            },
            spec_mode,
            max_pages: args.max_pages,
            prompt_source_digest: Some(chat_summary.prompt_source_digest.clone()),
            ..Default::default()
        };

        let preview = self
            .shared
            .services
            .generate_topology_with_progress(resolved.provider.as_ref(), &req, cancel, progress)
            .await
            .map_err(ToolExecError::from_app_err)?;

        if preview.status == SemanticHealStatus::ReadyForApproval {
            self.shared
                .services
                .runtime_runs
                .save_long_spec_preview_with_actor(&preview, Some(&self.actor))
                .map_err(ToolExecError::from_app_err)?;
        }

        let page_count = preview
            .proposed_document
            .as_ref()
            .map_or(0, |d| d.pages.len());
        self.audit(
            Some(&doc_id),
            "mcp_generate_architecture_preview",
            if preview.status == SemanticHealStatus::ReadyForApproval {
                "pending_approval"
            } else {
                "validation_failed"
            },
            json!({
                "proposal_id": preview.provenance.proposal_id,
                "prompt_source_digest": chat_summary.prompt_source_digest,
                "pages": page_count
            }),
            now,
        )?;

        let review_handoff = (preview.status == SemanticHealStatus::ReadyForApproval).then(|| {
            self.build_review_handoff(
                Some(&preview.provenance.document_id),
                &preview.provenance.proposal_id,
            )
        });
        build_bounded_mcp_preview_json(
            &preview,
            &chat_summary.prompt_source_digest,
            args.page_index,
            review_handoff.as_ref(),
        )
    }

    pub(crate) async fn tool_distill_spec_async(
        &self,
        args: DistillSpecArgs,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<Value, ToolExecError> {
        if cancel.is_cancelled() {
            return Err(ToolExecError::cancelled());
        }
        if args.prompt.trim().is_empty() {
            return Err(ToolExecError::invalid_input(
                "EMPTY_PROMPT",
                "prompt must not be empty",
            ));
        }
        if args.prompt.len() > MAX_INPUT_BYTES || args.prompt.chars().count() > MAX_INPUT_CHARS {
            return Err(ToolExecError::invalid_input(
                "INPUT_TOO_LARGE",
                format!(
                    "INPUT_TOO_LARGE: prompt exceeds {MAX_INPUT_BYTES} bytes / {MAX_INPUT_CHARS} chars"
                ),
            ));
        }

        let resolved = self
            .shared
            .services
            .models
            .resolve_provider_for_request(ResolveAiProviderRequest {
                model_profile_id: args.model_profile_id,
                provider: args.provider,
                model: args.model,
                ..Default::default()
            })
            .map_err(ToolExecError::from_app_err)?;

        let req_id = format!("mcp_distill_{}", unix_now_secs());
        let resp = self
            .shared
            .services
            .distill_spec_with_progress(
                resolved.provider.as_ref(),
                &DistillSpecRequest {
                    prompt: args.prompt,
                    request_id: req_id,
                    actor: self.actor.clone(),
                    model_profile_id: None,
                    provider: None,
                    model: resolved.effective_model,
                    max_output_tokens: resolved
                        .max_output_tokens
                        .unwrap_or(DISTILL_DEFAULT_MAX_OUTPUT_TOKENS),
                },
                cancel,
                progress,
            )
            .await
            .map_err(ToolExecError::from_app_err)?;

        let (redacted_brief, _) = Redactor::new().redact_text(&resp.brief_markdown);
        Ok(json!({
            "request_id": resp.request_id,
            "provider_id": resp.provider_id,
            "model_id": resp.model_id,
            "brief_markdown": redacted_brief,
            "input_chars": resp.input_chars,
            "output_chars": resp.output_chars,
            "detected_services": resp.detected_services,
            "prompt_redactions": resp.prompt_redactions,
            "mode": resp.mode
        }))
    }
}

fn build_bounded_mcp_preview_json(
    preview: &AiProposalPreview,
    source_digest: &str,
    page_index: Option<usize>,
    review_handoff: Option<&Value>,
) -> Result<Value, ToolExecError> {
    let total_pages = preview
        .proposed_document
        .as_ref()
        .map_or(0, |d| d.pages.len());
    if let Some(idx) = page_index {
        if total_pages > 0 && idx >= total_pages {
            return Err(ToolExecError::invalid_input(
                "PAGE_INDEX_OUT_OF_RANGE",
                format!("page_index {idx} out of range (total_pages={total_pages})"),
            ));
        }
    }

    let blueprint_summary = preview.blueprint.as_ref().map(|bp| {
        json!({
            "project_summary": bp.project_summary,
            "page_ids": bp.pages.iter().map(|p| p.page_id.as_str()).collect::<Vec<_>>(),
            "requirements_count": bp.requirements.len(),
            "cross_page_links_count": bp.cross_page_links.len(),
            "blueprint_hash": bp.blueprint_hash,
        })
    });

    let mut payload = build_preview_frame(
        preview,
        source_digest,
        blueprint_summary.clone(),
        page_index,
        total_pages,
        review_handoff,
    );
    if measure_tool_frame_bytes(&payload) <= MAX_MCP_PREVIEW_JSON_BYTES {
        return Ok(payload);
    }

    // Automatically paginate to page 0 when full multi-page frame exceeds 256 KiB.
    if page_index.is_none() && total_pages > 0 {
        payload = build_preview_frame(
            preview,
            source_digest,
            blueprint_summary.clone(),
            Some(0),
            total_pages,
            review_handoff,
        );
        payload["paginated"] = json!(true);
        if measure_tool_frame_bytes(&payload) <= MAX_MCP_PREVIEW_JSON_BYTES {
            return Ok(payload);
        }
    }

    // Final compact fallback keeping summary + coverage + whitelisted provenance <= 256 KiB frame.
    let mut compact = json!({
        "status": mcp_preview_status_str(&preview.status),
        "committed": false,
        "requires_human_approval": true,
        "proposal_id": preview.provenance.proposal_id,
        "kind": LONG_SPEC_PREVIEW_RUN_KIND,
        "state_revision": 0,
        "expires_at_epoch_secs": preview.provenance.expires_at_epoch_secs,
        "document_id": preview.provenance.document_id,
        "base_revision": preview.provenance.base_document_revision,
        "base_topology_fingerprint": preview.provenance.base_topology_fingerprint,
        "provider_id": preview.provenance.provider_id,
        "model_id": preview.provenance.model_id,
        "prompt_source_digest": source_digest,
        "prompt_redactions": preview.provenance.prompt_redactions,
        "total_pages": total_pages,
        "paginated": true,
        "truncated": true,
        "blueprint_summary": blueprint_summary,
        "coverage_report": preview.coverage_report,
        "long_spec_provenance": whitelist_provenance(json!(preview.long_spec_provenance)),
    });
    if let Some(h) = review_handoff {
        compact["review_handoff"] = h.clone();
    }
    Ok(compact)
}

fn build_preview_frame(
    preview: &AiProposalPreview,
    source_digest: &str,
    blueprint_summary: Option<Value>,
    page_index: Option<usize>,
    total_pages: usize,
    review_handoff: Option<&Value>,
) -> Value {
    let selected_page = page_index.and_then(|idx| {
        preview
            .proposed_document
            .as_ref()
            .and_then(|d| d.pages.get(idx))
            .map(|p| {
                json!({
                    "id": p.id,
                    "name": p.name,
                    "direction": p.direction,
                    "profiles": p.profiles,
                    "topology": p.topology,
                })
            })
    });
    let mut obj = json!({
        "status": mcp_preview_status_str(&preview.status),
        "committed": false,
        "requires_human_approval": true,
        "proposal_id": preview.provenance.proposal_id,
        "kind": LONG_SPEC_PREVIEW_RUN_KIND,
        "state_revision": 0,
        "expires_at_epoch_secs": preview.provenance.expires_at_epoch_secs,
        "document_id": preview.provenance.document_id,
        "base_revision": preview.provenance.base_document_revision,
        "base_topology_fingerprint": preview.provenance.base_topology_fingerprint,
        "provider_id": preview.provenance.provider_id,
        "model_id": preview.provenance.model_id,
        "prompt_source_digest": source_digest,
        "prompt_redactions": preview.provenance.prompt_redactions,
        "total_pages": total_pages,
        "blueprint_summary": blueprint_summary,
        "coverage_report": preview.coverage_report,
        "long_spec_provenance": whitelist_provenance(json!(preview.long_spec_provenance)),
        "validation_errors": preview.validation.errors().count(),
        "validation_warnings": preview.validation.warnings().count(),
    });
    if let Some(idx) = page_index {
        obj["page_index"] = json!(idx);
        obj["page"] = json!(selected_page);
    } else {
        obj["blueprint"] = json!(preview.blueprint);
    }
    if let Some(h) = review_handoff {
        obj["review_handoff"] = h.clone();
    }
    obj
}

fn mcp_preview_status_str(status: &SemanticHealStatus) -> &'static str {
    match status {
        SemanticHealStatus::ReadyForApproval => "pending_approval",
        SemanticHealStatus::Conflict => "conflict",
        SemanticHealStatus::ValidationFailed => "validation_failed",
    }
}

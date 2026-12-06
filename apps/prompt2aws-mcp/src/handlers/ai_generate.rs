//! Tool #26 (`p2a_generate_architecture_preview`) for single- and multi-page PRD preview (`B7-3`).
//!
//! Enforces bounded prompt limits, `AiEgressPolicy`, session `CancellationCheck`,
//! durable 15m `runtime_runs` persistence, `<= 256 KiB` paginated JSON response,
//! and zero exposure of raw prompt transcripts or approval secrets.

use p2a_ai::{
    NoopProgressSink, SemanticHealConfig, SemanticHealStatus, MAX_INPUT_BYTES, MAX_INPUT_CHARS,
};
use p2a_application::{
    summarize_prompt_for_chat, AiProposalPreview, GenerateTopologyRequest, LongSpecMode,
    ResolveAiProviderRequest,
};
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::protocol::rpc_framing::{map_app_err_to_rpc, unix_now_secs};
use crate::protocol::McpSession;
use crate::tools::GenerateArchitecturePreviewArgs;

pub const MAX_MCP_PREVIEW_JSON_BYTES: usize = 256 * 1024;

impl McpSession {
    pub(crate) fn tool_generate_architecture_preview(
        &mut self,
        args: GenerateArchitecturePreviewArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        if cancel.is_cancelled() {
            return Err((-32000, "MCP tool call cancelled by client".to_string()));
        }
        if args.prompt.trim().is_empty() {
            return Err((-32602, "prompt must not be empty".to_string()));
        }
        if args.prompt.len() > MAX_INPUT_BYTES || args.prompt.chars().count() > MAX_INPUT_CHARS {
            return Err((
                -32602,
                format!("INPUT_TOO_LARGE: prompt exceeds {MAX_INPUT_BYTES} bytes / {MAX_INPUT_CHARS} chars"),
            ));
        }
        let spec_mode = parse_mcp_spec_mode(args.spec_mode.as_deref())?;
        let chat_summary = summarize_prompt_for_chat(&args.prompt);

        let resolved = self
            .services
            .models
            .resolve_provider_for_request(ResolveAiProviderRequest {
                model_profile_id: args.model_profile_id,
                provider: args.provider,
                model: args.model,
                ..Default::default()
            })
            .map_err(map_app_err_to_rpc)?;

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
            actor: self.actor(),
            now_epoch_secs: now,
            ttl_secs: 900,
            heal_config: SemanticHealConfig {
                model: resolved.effective_model,
                ..Default::default()
            },
            spec_mode,
            max_pages: args.max_pages,
            prompt_source_digest: Some(chat_summary.prompt_source_digest.clone()),
            ..Default::default()
        };

        let handle = self.resolve_runtime_handle()?;
        let services = std::sync::Arc::clone(&self.services);
        let preview = handle
            .block_on(services.generate_topology_with_progress(
                resolved.provider.as_ref(),
                &req,
                cancel,
                &NoopProgressSink,
            ))
            .map_err(map_app_err_to_rpc)?;

        if preview.status == SemanticHealStatus::ReadyForApproval {
            self.services
                .runtime_runs
                .save_long_spec_preview(&preview)
                .map_err(map_app_err_to_rpc)?;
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

        build_bounded_mcp_preview_json(
            &preview,
            &chat_summary.prompt_source_digest,
            args.page_index,
        )
    }
}

fn parse_mcp_spec_mode(raw: Option<&str>) -> Result<LongSpecMode, (i32, String)> {
    match raw.unwrap_or("auto").trim().to_ascii_lowercase().as_str() {
        "" | "auto" => Ok(LongSpecMode::Auto),
        "standard" => Ok(LongSpecMode::Standard),
        "single_page" | "single-page" => Ok(LongSpecMode::SinglePage),
        "multi_page" | "multi-page" => Ok(LongSpecMode::MultiPage),
        other => Err((
            -32602,
            format!("invalid spec_mode '{other}'; expected auto|standard|single_page|multi_page"),
        )),
    }
}

fn build_bounded_mcp_preview_json(
    preview: &AiProposalPreview,
    source_digest: &str,
    page_index: Option<usize>,
) -> Result<Value, (i32, String)> {
    let total_pages = preview
        .proposed_document
        .as_ref()
        .map_or(0, |d| d.pages.len());
    if let Some(idx) = page_index {
        if total_pages > 0 && idx >= total_pages {
            return Err((
                -32602,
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
    );
    let encoded_len = serde_json::to_vec(&payload).map_or(usize::MAX, |v| v.len());
    if encoded_len <= MAX_MCP_PREVIEW_JSON_BYTES {
        return Ok(payload);
    }

    // Automatically paginate to page 0 when full multi-page payload exceeds 256 KiB.
    if page_index.is_none() && total_pages > 0 {
        payload = build_preview_frame(
            preview,
            source_digest,
            blueprint_summary.clone(),
            Some(0),
            total_pages,
        );
        payload["paginated"] = json!(true);
        if serde_json::to_vec(&payload).map_or(usize::MAX, |v| v.len())
            <= MAX_MCP_PREVIEW_JSON_BYTES
        {
            return Ok(payload);
        }
    }

    // Final compact fallback keeping summary + coverage + proposal metadata strictly <= 256 KiB.
    Ok(json!({
        "status": preview.status,
        "committed": false,
        "requires_human_approval": true,
        "proposal_id": preview.provenance.proposal_id,
        "document_id": preview.provenance.document_id,
        "base_revision": preview.provenance.base_document_revision,
        "base_topology_fingerprint": preview.provenance.base_topology_fingerprint,
        "provider_id": preview.provenance.provider_id,
        "model_id": preview.provenance.model_id,
        "prompt_source_digest": source_digest,
        "prompt_redactions": preview.provenance.prompt_redactions,
        "total_pages": total_pages,
        "paginated": true,
        "blueprint_summary": blueprint_summary,
        "coverage_report": preview.coverage_report,
        "long_spec_provenance": preview.long_spec_provenance,
    }))
}

fn build_preview_frame(
    preview: &AiProposalPreview,
    source_digest: &str,
    blueprint_summary: Option<Value>,
    page_index: Option<usize>,
    total_pages: usize,
) -> Value {
    let selected_page = page_index.and_then(|idx| {
        preview
            .proposed_document
            .as_ref()
            .and_then(|d| d.pages.get(idx))
    });
    let selected_layout = page_index.and_then(|idx| preview.page_layouts.get(idx));
    let mut obj = json!({
        "status": preview.status,
        "committed": false,
        "requires_human_approval": true,
        "proposal_id": preview.provenance.proposal_id,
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
        "long_spec_provenance": preview.long_spec_provenance,
        "validation_errors": preview.validation.errors().count(),
        "validation_warnings": preview.validation.warnings().count(),
    });
    if let Some(idx) = page_index {
        obj["page_index"] = json!(idx);
        obj["page"] = json!(selected_page);
        obj["page_layout"] = json!(selected_layout);
    } else {
        obj["blueprint"] = json!(preview.blueprint);
        obj["page_layouts"] = json!(preview.page_layouts);
    }
    obj
}

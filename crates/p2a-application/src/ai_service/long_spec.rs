//! Long-spec multi-page preview synthesis & `runtime_runs` persistence helpers (`WL-B7-2`, `B7-C07`).
//!
//! Pure core (zero OS, network, or runtime dependencies): validates every generated page with `ArchitectureValidator`,
//! computes deterministic Rust `layout_page` on all `1..=N` pages, and supports durable
//! `long_spec_preview` persistence with 15m TTL.

use p2a_ai::{
    analyze_spec, run_long_spec_synthesis, AiEgressPolicy, AiError, AiProgressEvent,
    AiProgressSink, AiProgressStage, LongSpecMode, LongSpecSynthesisRequest, SemanticHealConfig,
    SemanticHealStatus, SpecTier, DEFAULT_COVERAGE_THRESHOLD_PCT, MAX_BLUEPRINT_PAGES,
    MAX_BLUEPRINT_REQUIREMENTS,
};
use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutResult};
use p2a_ports::{AiProviderPort, CancellationCheck, PolicyPort, ProposedAction};
use p2a_schema::model::ArchitecturePage;
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use p2a_security_core::Redactor;

use super::types::{
    build_provenance, AiProposalPreview, ChatHistoryTurn, GenerateTopologyRequest,
    ProvenanceBuildInput,
};
use crate::ApplicationError;

const MAX_CHAT_HISTORY_TURNS: usize = 6;
const MAX_CHAT_TURN_CHARS: usize = 399;

pub(super) fn build_prompt_with_history(user_prompt: &str, history: &[ChatHistoryTurn]) -> String {
    if history.is_empty() {
        return user_prompt.to_string();
    }
    let start = history.len().saturating_sub(MAX_CHAT_HISTORY_TURNS);
    let mut lines = Vec::new();
    for turn in &history[start..] {
        let role = match turn.role.trim().to_ascii_lowercase().as_str() {
            "assistant" => "assistant",
            "system" => "system",
            _ => "user",
        };
        let sanitized =
            p2a_security_core::sanitize_untrusted_context(&turn.content, MAX_CHAT_TURN_CHARS);
        let trimmed = sanitized.trim();
        if !trimmed.is_empty() {
            let bounded: String = trimmed.chars().take(MAX_CHAT_TURN_CHARS).collect();
            lines.push(format!("- {role}: {bounded}"));
        }
    }
    if lines.is_empty() {
        return user_prompt.to_string();
    }
    format!(
        "RECENT CONVERSATION CONTEXT:\n{}\n\nCURRENT REQUEST:\n{}",
        lines.join("\n"),
        user_prompt
    )
}

/// Prepares bounded prompt context and token budget policy for `patch_topology_with_progress`.
pub(super) fn prepare_patch_prompt_and_heal_config(
    page: &ArchitecturePage,
    user_prompt: &str,
    history: &[ChatHistoryTurn],
    base_cfg: &SemanticHealConfig,
) -> (String, SemanticHealConfig) {
    let page_is_empty = page.topology.containers.is_empty()
        && page.topology.nodes.is_empty()
        && page.topology.edges.is_empty()
        && page.topology.annotations.is_empty();
    let raw_tier = analyze_spec(user_prompt).ok().map(|a| a.tier);
    let effective_prompt =
        if page_is_empty && matches!(raw_tier, Some(SpecTier::Long | SpecTier::UltraLong)) {
            user_prompt.to_string()
        } else {
            build_prompt_with_history(user_prompt, history)
        };

    let mut heal_cfg = base_cfg.clone();
    let effective_tier = analyze_spec(&effective_prompt).ok().map(|a| a.tier);
    if (matches!(effective_tier, Some(SpecTier::Long | SpecTier::UltraLong))
        || !heal_cfg.image_attachments.is_empty())
        && heal_cfg.egress_policy.max_total_tokens == AiEgressPolicy::default().max_total_tokens
    {
        heal_cfg.egress_policy.max_total_tokens = AiEgressPolicy::for_long_spec().max_total_tokens;
    }

    (effective_prompt, heal_cfg)
}

pub(super) struct MultiPageSynthesisInput<'a> {
    pub catalog: &'a CatalogRegistry,
    pub policy: &'a dyn PolicyPort,
    pub provider: &'a dyn AiProviderPort,
    pub starter: &'a ArchitectureDocument,
    pub req: &'a GenerateTopologyRequest,
    pub effective_mode: LongSpecMode,
    pub cancel: &'a dyn CancellationCheck,
    pub progress: &'a dyn AiProgressSink,
}

pub(super) async fn synthesize_multi_page_preview(
    input: MultiPageSynthesisInput<'_>,
) -> Result<AiProposalPreview, ApplicationError> {
    let MultiPageSynthesisInput {
        catalog,
        policy,
        provider,
        starter,
        req,
        effective_mode,
        cancel,
        progress,
    } = input;
    let base_topo_fp = fingerprint_topology(starter).map_err(schema_ai_err)?;
    let base_full_fp = fingerprint_full(starter).map_err(schema_ai_err)?;

    let max_pages = req
        .max_pages
        .map(|n| usize::from(n).clamp(1, MAX_BLUEPRINT_PAGES))
        .unwrap_or_else(|| {
            if effective_mode == LongSpecMode::SinglePage {
                1
            } else {
                MAX_BLUEPRINT_PAGES
            }
        });
    let max_requirements = req
        .max_requirements
        .map(|n| usize::from(n).clamp(1, MAX_BLUEPRINT_REQUIREMENTS))
        .unwrap_or(MAX_BLUEPRINT_REQUIREMENTS);

    let policy_max_deadline = req.heal_config.admission_policy.deadline_ms.max(1);
    let clamped_deadline = req
        .deadline_ms
        .or(req.heal_config.deadline_ms)
        .map(|ms| ms.clamp(1, policy_max_deadline));

    let mut heal_cfg = req.heal_config.clone();
    heal_cfg.spec_mode = effective_mode;
    heal_cfg.deadline_ms = clamped_deadline;
    if heal_cfg.egress_policy.max_total_tokens == AiEgressPolicy::default().max_total_tokens {
        heal_cfg.egress_policy.max_total_tokens = AiEgressPolicy::for_long_spec().max_total_tokens;
    }

    let synth = run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider,
        registry: catalog,
        document_id: &req.document_id,
        document_title: &req.document_title,
        user_prompt: &req.user_prompt,
        request_id: &req.request_id,
        config: &heal_cfg,
        max_pages,
        max_requirements,
        coverage_threshold_pct: DEFAULT_COVERAGE_THRESHOLD_PCT,
        cancel,
        progress,
    })
    .await?;

    if cancel.is_cancelled() {
        return Err(ApplicationError::Ai(AiError::Cancelled));
    }

    let (_, prompt_redaction_report) = Redactor::new().redact_text(&req.user_prompt);
    let mut page_layouts = Vec::new();
    let (status, proposed_document) = if synth.validation.has_errors() {
        (SemanticHealStatus::ValidationFailed, None)
    } else {
        progress.on_progress(AiProgressEvent::new(
            req.request_id.clone(),
            provider.provider_id(),
            AiProgressStage::RenderingPreview,
            1,
            1,
            format!(
                "Computing deterministic Rust layout for {} page(s)...",
                synth.document.pages.len()
            ),
        ));
        for page in &synth.document.pages {
            if cancel.is_cancelled() {
                return Err(ApplicationError::Ai(AiError::Cancelled));
            }
            let layout: LayoutResult = layout_page(
                &synth.document,
                &page.id,
                &req.layout_options,
                &ApproxTextMeasurer,
                &|| cancel.is_cancelled(),
            )?;
            page_layouts.push(layout);
        }
        progress.on_progress(AiProgressEvent::new(
            req.request_id.clone(),
            provider.provider_id(),
            AiProgressStage::Ready,
            1,
            1,
            format!(
                "Multi-page preview ({} page(s)) ready for approval.",
                page_layouts.len()
            ),
        ));
        (SemanticHealStatus::ReadyForApproval, Some(synth.document))
    };

    let layout_preview = page_layouts.first().cloned();
    let affected_elements = proposed_document
        .as_ref()
        .map(|doc| {
            doc.pages
                .iter()
                .map(|p| p.topology.nodes.len() + p.topology.containers.len())
                .sum()
        })
        .unwrap_or(0);
    let page_count = proposed_document.as_ref().map_or(0, |d| d.pages.len());
    let summary_text = format!("Multi-page long-spec architecture ({page_count} page(s))");

    let approval_decision = policy.evaluate_approval(
        &req.actor,
        &ProposedAction::CommitAiProposal {
            has_destructive_deletes: false,
            affected_elements,
            summary: summary_text,
        },
    );

    let caps = provider.capabilities();
    let model_id = heal_cfg
        .model
        .clone()
        .unwrap_or_else(|| caps.model_id.clone());
    let ttl = req.ttl_secs.clamp(60, 86_400);
    let provenance = build_provenance(ProvenanceBuildInput {
        doc: starter,
        page_id: &req.page_id,
        base_topo_fp: &base_topo_fp,
        base_full_fp: &base_full_fp,
        provider_id: provider.provider_id(),
        model_id: &model_id,
        request_id: &req.request_id,
        capabilities: caps,
        created_at_epoch_secs: req.now_epoch_secs,
        expires_at_epoch_secs: req.now_epoch_secs.saturating_add(ttl),
        prompt_redactions: prompt_redaction_report.redacted_count,
    });
    let requires_approval = approval_decision.requires_approval() || approval_decision.is_denied();

    Ok(AiProposalPreview {
        status,
        provenance,
        rounds_used: 1,
        traces: Vec::new(),
        proposed_document,
        pass1_document: None,
        patch: None,
        diff: None,
        conflicts: Vec::new(),
        validation: synth.validation,
        layout_preview,
        page_layouts,
        blueprint: Some(synth.blueprint),
        coverage_report: Some(synth.coverage_report),
        long_spec_provenance: Some(synth.provenance),
        normalization_report: synth.normalization_report,
        approval_decision,
        requires_approval,
        last_raw_response_redacted: None,
    })
}

fn schema_ai_err(err: p2a_schema::SchemaError) -> ApplicationError {
    ApplicationError::Ai(AiError::InvalidInput {
        code: "AI_SCHEMA_ERROR",
        message: err.to_string(),
    })
}

//! Application use cases `GenerateTopology`, `PatchTopology`, and `CommitAiProposal`.
//!
//! Pure core: orchestrates `p2a-ai`, `p2a-ports`, `p2a-validator`,
//! and `p2a-layout` without touching Tokio, HTTP, or the filesystem.

mod ask;
mod commit;
mod long_spec;
mod long_spec_runs;
mod types;

pub use types::{
    redact_chat_text, summarize_prompt_for_chat, AiProposalPreview, AskArchitectureRequest,
    AskArchitectureResponse, BoundedChatSummary, ChatHistoryTurn, CommitProposalRequest,
    CommitProposalResult, GenerateTopologyRequest, PatchTopologyRequest, ProposalAuditEvent,
    ProposalProvenance, LONG_SPEC_PREVIEW_RUN_KIND, MAX_ASK_CONTEXT_BYTES, MAX_ASK_PROMPT_BYTES,
    MAX_BOUNDED_CHAT_EXCERPT_BYTES,
};

use std::collections::BTreeMap;

use p2a_ai::{
    ai_error_codes, analyze_spec, run_semantic_healing_with_progress, summarize_topology_patch,
    validate_mode_admission, AiError, AiProgressEvent, AiProgressSink, AiProgressStage,
    LongSpecMode, NoopProgressSink, SemanticHealOutcome, SemanticHealStatus, SpecTier,
};
use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutResult};
use p2a_ports::{AiProviderPort, CancellationCheck, PolicyPort, ProposedAction};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, AiSelection,
    ArchitectureDocument, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

use self::types::{build_provenance, ProvenanceBuildInput};
use crate::ApplicationError;

/// Stateless application service orchestrating AI generation, patching, and approval-gated commit.
pub struct AiArchitectureService<'a> {
    catalog: &'a CatalogRegistry,
    policy: &'a dyn PolicyPort,
}

impl std::fmt::Debug for AiArchitectureService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiArchitectureService").finish()
    }
}

impl<'a> AiArchitectureService<'a> {
    pub fn new(catalog: &'a CatalogRegistry, policy: &'a dyn PolicyPort) -> Self {
        Self { catalog, policy }
    }

    /// Creates an empty canonical AWS starter document and generates a preview proposal.
    pub async fn generate_topology(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiProposalPreview, ApplicationError> {
        self.generate_topology_with_progress(provider, req, cancel, &NoopProgressSink)
            .await
    }

    /// Variant of `generate_topology` emitting realtime `AiProgressEvent` updates.
    pub async fn generate_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        if cancel.is_cancelled() {
            return Err(ApplicationError::Ai(AiError::Cancelled));
        }
        let starter = build_starter_document(req);
        let analysis = analyze_spec(&req.user_prompt)?;
        let effective_mode = if req.spec_mode != LongSpecMode::Auto {
            req.spec_mode
        } else {
            req.heal_config.spec_mode
        };
        validate_mode_admission(&analysis, effective_mode)?;

        if !req.heal_config.image_attachments.is_empty()
            && (analysis.tier == SpecTier::UltraLong
                || req.heal_config.image_attachments.len() > 4
                || effective_mode == LongSpecMode::MultiPage)
        {
            return Err(ApplicationError::Ai(AiError::InvalidInput {
                code: ai_error_codes::MODE_BUDGET_EXCEEDED,
                message: "combining Vision images with multi-page or ultra-long synthesis exceeds bounded multimodal budget".to_string(),
            }));
        }

        let use_fast_path = (analysis.tier == SpecTier::Standard
            && matches!(effective_mode, LongSpecMode::Auto | LongSpecMode::Standard))
            || (!req.heal_config.image_attachments.is_empty()
                && analysis.tier != SpecTier::UltraLong);

        if use_fast_path {
            let patch_req = PatchTopologyRequest {
                page_id: req.page_id.clone(),
                user_prompt: req.user_prompt.clone(),
                selection: AiSelection::default(),
                request_id: req.request_id.clone(),
                actor: req.actor.clone(),
                now_epoch_secs: req.now_epoch_secs,
                ttl_secs: req.ttl_secs,
                heal_config: req.heal_config.clone(),
                layout_options: req.layout_options.clone(),
                history_context: Vec::new(),
            };
            return self
                .patch_topology_with_progress(provider, &starter, &patch_req, cancel, progress)
                .await;
        }

        long_spec::synthesize_multi_page_preview(
            self,
            provider,
            &starter,
            req,
            effective_mode,
            cancel,
            progress,
        )
        .await
    }

    /// Runs bounded semantic patching against `base_doc` and returns a non-mutating preview.
    pub async fn patch_topology(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiProposalPreview, ApplicationError> {
        self.patch_topology_with_progress(provider, base_doc, req, cancel, &NoopProgressSink)
            .await
    }

    /// Variant of `patch_topology` emitting realtime `AiProgressEvent` updates.
    pub async fn patch_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let page = base_doc
            .pages
            .iter()
            .find(|p| p.id == req.page_id)
            .ok_or_else(|| ApplicationError::PageNotFound {
                page_id: req.page_id.clone(),
            })?;

        let base_topo_fp = fingerprint_topology(base_doc).map_err(|err| {
            ApplicationError::Ai(AiError::InvalidInput {
                code: "AI_SCHEMA_ERROR",
                message: err.to_string(),
            })
        })?;
        let base_full_fp = fingerprint_full(base_doc).map_err(|err| {
            ApplicationError::Ai(AiError::InvalidInput {
                code: "AI_SCHEMA_ERROR",
                message: err.to_string(),
            })
        })?;

        let effective_prompt = build_prompt_with_history(&req.user_prompt, &req.history_context);

        let heal = run_semantic_healing_with_progress(
            provider,
            self.catalog,
            base_doc,
            &req.page_id,
            &effective_prompt,
            req.selection.clone(),
            &req.request_id,
            &req.heal_config,
            cancel,
            progress,
        )
        .await?;

        let diff = heal
            .applied_patch
            .as_ref()
            .map(|p| summarize_topology_patch(page, p));

        let layout_preview = compute_layout_preview(&heal, req, cancel, progress)?;

        let (has_destructive_deletes, affected_elements, summary_text) = match &diff {
            Some(d) => (
                d.has_destructive_deletes,
                d.affected_elements,
                d.patch_summary.clone(),
            ),
            None => (false, 0, "unapplied AI proposal".to_string()),
        };

        let approval_decision = self.policy.evaluate_approval(
            &req.actor,
            &ProposedAction::CommitAiProposal {
                has_destructive_deletes,
                affected_elements,
                summary: summary_text,
            },
        );

        let ttl = req.ttl_secs.clamp(60, 86_400);
        let provenance = build_provenance(ProvenanceBuildInput {
            doc: base_doc,
            page_id: &req.page_id,
            base_topo_fp: &base_topo_fp,
            base_full_fp: &base_full_fp,
            provider_id: &heal.provider_id,
            model_id: &heal.model_id,
            request_id: &req.request_id,
            capabilities: provider.capabilities(),
            created_at_epoch_secs: req.now_epoch_secs,
            expires_at_epoch_secs: req.now_epoch_secs.saturating_add(ttl),
            prompt_redactions: heal.prompt_redactions,
        });

        let requires_approval =
            approval_decision.requires_approval() || approval_decision.is_denied();

        let page_layouts: Vec<LayoutResult> = layout_preview.iter().cloned().collect();

        Ok(AiProposalPreview {
            status: heal.status,
            provenance,
            rounds_used: heal.rounds_used,
            traces: heal.traces,
            proposed_document: heal.proposed_document,
            pass1_document: heal.pass1_document,
            patch: heal.applied_patch,
            diff,
            conflicts: heal.conflicts,
            validation: heal.validation,
            layout_preview,
            page_layouts,
            blueprint: None,
            coverage_report: None,
            long_spec_provenance: None,
            normalization_report: heal.normalization_report,
            approval_decision,
            requires_approval,
            last_raw_response_redacted: heal.last_raw_response_redacted,
        })
    }
}

fn build_starter_document(req: &GenerateTopologyRequest) -> ArchitectureDocument {
    let starter = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: req.document_id.clone(),
            title: req.document_title.clone(),
            description: Some("Generated via prompt2aws semantic AI engine".to_string()),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["ai-generated".to_string()],
        },
        pages: vec![ArchitecturePage {
            id: req.page_id.clone(),
            name: req.page_name.clone(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology::default(),
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: DocumentProfiles::default(),
        extensions: BTreeMap::new(),
    };
    canonicalize_document(&starter)
}

fn compute_layout_preview(
    heal: &SemanticHealOutcome,
    req: &PatchTopologyRequest,
    cancel: &dyn CancellationCheck,
    progress: &dyn AiProgressSink,
) -> Result<Option<LayoutResult>, ApplicationError> {
    if heal.status != SemanticHealStatus::ReadyForApproval {
        return Ok(None);
    }
    let Some(ref proposed) = heal.proposed_document else {
        return Ok(None);
    };
    let target_page_is_empty = proposed
        .pages
        .iter()
        .find(|p| p.id == req.page_id)
        .is_some_and(|p| p.topology.containers.is_empty() && p.topology.nodes.is_empty());
    if target_page_is_empty
        && heal
            .applied_patch
            .as_ref()
            .is_some_and(|p| p.operations.is_empty())
    {
        return Ok(None);
    }
    progress.on_progress(AiProgressEvent::new(
        req.request_id.clone(),
        heal.provider_id.clone(),
        AiProgressStage::RenderingPreview,
        heal.rounds_used,
        req.heal_config.max_heal_rounds,
        "Computing deterministic Rust layout preview...",
    ));
    let computed = match layout_page(
        proposed,
        &req.page_id,
        &req.layout_options,
        &ApproxTextMeasurer,
        &|| cancel.is_cancelled(),
    ) {
        Ok(res) => res,
        Err(err) => {
            progress.on_progress(AiProgressEvent::new(
                req.request_id.clone(),
                heal.provider_id.clone(),
                AiProgressStage::Failed,
                heal.rounds_used,
                req.heal_config.max_heal_rounds,
                format!("Layout preview failed: {}", err.error_code()),
            ));
            return Err(err.into());
        }
    };
    progress.on_progress(AiProgressEvent::new(
        req.request_id.clone(),
        heal.provider_id.clone(),
        AiProgressStage::Ready,
        heal.rounds_used,
        req.heal_config.max_heal_rounds,
        "Visual preview ready for approval.",
    ));
    Ok(Some(computed))
}

const MAX_CHAT_HISTORY_TURNS: usize = 6;
const MAX_CHAT_TURN_CHARS: usize = 399;

fn build_prompt_with_history(user_prompt: &str, history: &[ChatHistoryTurn]) -> String {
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use p2a_ai::{FnProgressSink, SemanticHealConfig};
    use p2a_layout::LayoutOptions;
    use p2a_ports::{ApprovalActor, NeverCancelled};
    use p2a_schema::{TopologyPatch, ValidationReport};

    use super::*;

    #[test]
    fn empty_preview_guard_skips_empty_patch() -> Result<(), Box<dyn std::error::Error>> {
        let empty_doc = build_starter_document(&GenerateTopologyRequest::default());
        let patch: TopologyPatch = serde_json::from_str(
            r#"{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"","summary":"Empty","source":{"actor":"ai","request_id":"r"},"operations":[]}"#,
        )?;
        let heal = SemanticHealOutcome {
            status: SemanticHealStatus::ReadyForApproval,
            provider_id: "mock".to_string(),
            model_id: "mock-1".to_string(),
            request_id: "req-empty-guard".to_string(),
            rounds_used: 1,
            cumulative_tokens: 0,
            traces: Vec::new(),
            proposed_document: Some(empty_doc),
            pass1_document: None,
            applied_patch: Some(patch),
            conflicts: Vec::new(),
            validation: ValidationReport::default(),
            normalization_report: None,
            last_raw_response_redacted: None,
            prompt_redactions: 0,
        };
        let req = PatchTopologyRequest {
            page_id: "page_main".to_string(),
            user_prompt: "Generate VPC".to_string(),
            selection: AiSelection::default(),
            request_id: "req-empty-guard".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 0,
            ttl_secs: 300,
            heal_config: SemanticHealConfig::default(),
            layout_options: LayoutOptions::default(),
            history_context: Vec::new(),
        };
        let events: Mutex<Vec<AiProgressEvent>> = Mutex::new(Vec::new());
        let sink = FnProgressSink(|ev| {
            if let Ok(mut guard) = events.lock() {
                guard.push(ev);
            }
        });
        let preview = compute_layout_preview(&heal, &req, &NeverCancelled, &sink)?;
        assert!(preview.is_none());
        let emitted = events.lock().map_or(1, |g| g.len());
        assert_eq!(emitted, 0);
        Ok(())
    }
}

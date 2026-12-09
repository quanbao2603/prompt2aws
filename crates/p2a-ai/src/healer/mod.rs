//! Bounded semantic self-healing engine (`AGENTS.md` §7.2 & §12).

mod catalog_canonicalize;
mod egress;
mod loop_engine;
pub mod topology_hygiene;
mod vision_audit;
mod vision_heuristics;
mod vision_sanity;

use std::sync::Arc;

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiImageAttachment, AiProviderPort, CancellationCheck, TokenUsage};
use p2a_schema::patch::PatchConflict;
use p2a_schema::{
    AiSelection, ArchitectureDocument, CatalogHint, TopologyPatch, ValidationIssue,
    ValidationReport,
};
use p2a_security_core::Redactor;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::context::DEFAULT_MAX_CATALOG_HINTS;
use crate::error::AiError;
use crate::long_spec::LongSpecMode;
use crate::progress::{AiProgressEvent, AiProgressSink, AiProgressStage, NoopProgressSink};

pub use catalog_canonicalize::canonicalize_patch_catalog_refs;
pub use egress::{
    compute_effective_long_spec_budget, AiEgressPolicy, EffectiveLongSpecBudget,
    LongSpecAdmissionPolicy, MonotonicBudgetTracker,
};
pub use loop_engine::run_semantic_healing_request;
pub use topology_hygiene::{
    extract_source_boundary_evidence, normalize_ai_topology_patch, HygieneChange, HygieneContext,
    HygieneDiagnostic, HygieneError, HygieneMode, HygieneRule, NormalizationReport,
    SourceBoundaryEvidence, HYGIENE_RULE_VERSION, MAX_EDGE_LABEL_SCALARS, MAX_HYGIENE_APPLIED,
    MAX_HYGIENE_DIAGNOSTICS, MAX_HYGIENE_TEXT_SCALARS,
};
pub use vision_heuristics::{
    find_disconnected_component_groups, find_isolated_vision_nodes,
    find_suspicious_aws_edge_anomalies, DisconnectedComponentGroup,
    AI_VISION_DISCONNECTED_GROUP_CODE, AI_VISION_EDGE_AUDIT_CODE, AI_VISION_EDGE_SANITY_CODE,
    AI_VISION_ISOLATED_NODE_CODE,
};

/// Hard ceiling on self-healing rounds (`AGENTS.md` §7.2).
pub const MAX_ALLOWED_HEAL_ROUNDS: u8 = 5;

/// Cohesive request bundle for [`run_semantic_healing_request`].
pub struct SemanticHealRequest<'a> {
    pub provider: &'a dyn AiProviderPort,
    pub registry: &'a CatalogRegistry,
    pub base_doc: &'a ArchitectureDocument,
    pub page_id: &'a str,
    pub user_prompt: &'a str,
    pub selection: AiSelection,
    pub request_id: &'a str,
    pub config: &'a SemanticHealConfig,
    pub cancel: &'a dyn CancellationCheck,
    pub progress: &'a dyn AiProgressSink,
}

impl std::fmt::Debug for SemanticHealRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SemanticHealRequest")
            .field("provider", &self.provider.provider_id())
            .field("page_id", &self.page_id)
            .field("request_id", &self.request_id)
            .field("config", &self.config)
            .finish()
    }
}

pub(crate) fn usage_token_count(usage: &TokenUsage) -> u32 {
    let io_sum = usage
        .input_tokens
        .unwrap_or(0)
        .saturating_add(usage.output_tokens.unwrap_or(0));
    io_sum.max(usage.total_tokens.unwrap_or(0))
}

pub(crate) struct HealRunCtx<'a> {
    pub(crate) provider: &'a dyn AiProviderPort,
    pub(crate) registry: &'a CatalogRegistry,
    pub(crate) base_doc: &'a ArchitectureDocument,
    pub(crate) page_id: &'a str,
    pub(crate) user_prompt: &'a str,
    pub(crate) selection: AiSelection,
    pub(crate) request_id: &'a str,
    pub(crate) config: &'a SemanticHealConfig,
    pub(crate) cancel: &'a dyn CancellationCheck,
    pub(crate) progress: &'a dyn AiProgressSink,
    pub(crate) provider_id: String,
    pub(crate) has_images: bool,
    pub(crate) effective_max_output_tokens: u32,
    pub(crate) effective_max_context_bytes: usize,
    pub(crate) clock: MonotonicClock,
    pub(crate) hints: Vec<CatalogHint>,
    pub(crate) validator: ArchitectureValidator<'a>,
    pub(crate) redactor: Redactor,
}

impl HealRunCtx<'_> {
    pub(crate) fn elapsed_ms(&self) -> u64 {
        self.clock.elapsed_ms()
    }

    pub(crate) fn emit(&self, stage: AiProgressStage, round: u8, message: String) {
        self.progress.on_progress(AiProgressEvent::new(
            self.request_id,
            self.provider_id.clone(),
            stage,
            round,
            self.config.max_heal_rounds,
            message,
        ));
    }
}

pub(crate) struct ReadySnapshot {
    pub(crate) outcome: SemanticHealOutcome,
    pub(crate) high_signal_warning_count: usize,
}

pub(crate) struct HealLoopState {
    pub(crate) feedback_errors: Vec<ValidationIssue>,
    pub(crate) traces: Vec<HealRoundTrace>,
    pub(crate) last_validation: ValidationReport,
    pub(crate) last_raw_redacted: Option<String>,
    pub(crate) last_model_id: String,
    pub(crate) prompt_redactions: usize,
    pub(crate) cumulative_tokens: u32,
    pub(crate) budget_tracker: MonotonicBudgetTracker,
    pub(crate) ready_snapshot: Option<ReadySnapshot>,
}

pub(crate) struct ReadyOutcomeInput<'a> {
    pub(crate) provider_id: String,
    pub(crate) request_id: &'a str,
    pub(crate) rounds_used: u8,
    pub(crate) document: ArchitectureDocument,
    pub(crate) patch: TopologyPatch,
    pub(crate) validation: ValidationReport,
    pub(crate) normalization_report: Option<NormalizationReport>,
}

impl HealLoopState {
    fn build_outcome(
        &self,
        input: ReadyOutcomeInput<'_>,
        traces: Vec<HealRoundTrace>,
        last_raw_response_redacted: Option<String>,
    ) -> SemanticHealOutcome {
        SemanticHealOutcome {
            status: SemanticHealStatus::ReadyForApproval,
            provider_id: input.provider_id,
            model_id: self.last_model_id.clone(),
            request_id: input.request_id.to_string(),
            rounds_used: input.rounds_used,
            cumulative_tokens: self.cumulative_tokens,
            traces,
            proposed_document: Some(input.document),
            pass1_document: None,
            applied_patch: Some(input.patch),
            conflicts: Vec::new(),
            validation: input.validation,
            normalization_report: input.normalization_report,
            last_raw_response_redacted,
            prompt_redactions: self.prompt_redactions,
        }
    }

    pub(crate) fn take_ready_outcome(
        &mut self,
        input: ReadyOutcomeInput<'_>,
    ) -> SemanticHealOutcome {
        let traces = std::mem::take(&mut self.traces);
        let last_raw = self.last_raw_redacted.take();
        self.build_outcome(input, traces, last_raw)
    }

    pub(crate) fn build_ready_snapshot(
        &self,
        input: ReadyOutcomeInput<'_>,
        high_signal_warning_count: usize,
    ) -> ReadySnapshot {
        ReadySnapshot {
            outcome: self.build_outcome(input, self.traces.clone(), self.last_raw_redacted.clone()),
            high_signal_warning_count,
        }
    }

    pub(crate) fn finalize_ready_snapshot(&mut self) -> Option<SemanticHealOutcome> {
        let mut snapshot = self.ready_snapshot.take()?;
        snapshot.outcome.cumulative_tokens = self.cumulative_tokens;
        snapshot.outcome.traces = std::mem::take(&mut self.traces);
        Some(snapshot.outcome)
    }
}

pub(crate) struct Pass1Candidate {
    pub(crate) round: u8,
    pub(crate) provider_id: String,
    pub(crate) usage: TokenUsage,
    pub(crate) warning_count: usize,
    pub(crate) candidate: ArchitectureDocument,
    pub(crate) patch: TopologyPatch,
    pub(crate) val_report: ValidationReport,
    pub(crate) norm_report: NormalizationReport,
}

#[derive(Clone)]
pub struct MonotonicClock(Arc<dyn Fn() -> u64 + Send + Sync>);

impl std::fmt::Debug for MonotonicClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MonotonicClock").finish()
    }
}

impl MonotonicClock {
    pub fn from_fn(f: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub fn platform_start() -> Self {
        let start = std::time::Instant::now();
        Self(Arc::new(move || {
            u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
        }))
    }

    pub fn elapsed_ms(&self) -> u64 {
        (self.0)()
    }
}

#[derive(Debug, Clone)]
pub struct SemanticHealConfig {
    pub max_heal_rounds: u8,
    pub max_catalog_hints: usize,
    pub max_output_tokens: u32,
    pub model: Option<String>,
    pub validator_options: ValidatorOptions,
    pub egress_policy: AiEgressPolicy,
    pub image_attachments: Vec<AiImageAttachment>,
    pub spec_mode: LongSpecMode,
    pub admission_policy: LongSpecAdmissionPolicy,
    pub deadline_ms: Option<u64>,
    pub clock: Option<MonotonicClock>,
    pub peer_supports_edge_description: bool,
    pub source_evidence: Option<SourceBoundaryEvidence>,
}

impl Default for SemanticHealConfig {
    fn default() -> Self {
        Self {
            max_heal_rounds: 3,
            max_catalog_hints: DEFAULT_MAX_CATALOG_HINTS,
            max_output_tokens: 4096,
            model: None,
            validator_options: ValidatorOptions::default(),
            egress_policy: AiEgressPolicy::default(),
            image_attachments: Vec::new(),
            spec_mode: LongSpecMode::Auto,
            admission_policy: LongSpecAdmissionPolicy::default(),
            deadline_ms: None,
            clock: None,
            peer_supports_edge_description: true,
            source_evidence: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealRoundOutcome {
    Passed,
    WireParseFailed,
    EditGateConflict,
    ValidationFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealRoundTrace {
    pub round: u8,
    pub outcome: HealRoundOutcome,
    pub error_count: usize,
    pub warning_count: usize,
    pub usage: TokenUsage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticHealStatus {
    ReadyForApproval,
    Conflict,
    ValidationFailed,
}

#[derive(Debug, Clone)]
pub struct SemanticHealOutcome {
    pub status: SemanticHealStatus,
    pub provider_id: String,
    pub model_id: String,
    pub request_id: String,
    pub rounds_used: u8,
    pub cumulative_tokens: u32,
    pub traces: Vec<HealRoundTrace>,
    pub proposed_document: Option<ArchitectureDocument>,
    pub pass1_document: Option<ArchitectureDocument>,
    pub applied_patch: Option<TopologyPatch>,
    pub conflicts: Vec<PatchConflict>,
    pub validation: ValidationReport,
    pub normalization_report: Option<NormalizationReport>,
    pub last_raw_response_redacted: Option<String>,
    pub prompt_redactions: usize,
}

/// Runs bounded semantic generation/patching with strict wire firewalling, Edit Gate checks,
/// and domain + AWS validation. NEVER commits or writes to disk.
///
/// Prefer [`run_semantic_healing_request`] with [`SemanticHealRequest`] for new call sites;
/// this positional wrapper is preserved for backward compatibility across sibling crates.
#[allow(clippy::too_many_arguments)]
pub async fn run_semantic_healing(
    provider: &dyn AiProviderPort,
    registry: &CatalogRegistry,
    base_doc: &ArchitectureDocument,
    page_id: &str,
    user_prompt: &str,
    selection: AiSelection,
    request_id: &str,
    config: &SemanticHealConfig,
    cancel: &dyn CancellationCheck,
) -> Result<SemanticHealOutcome, AiError> {
    run_semantic_healing_request(SemanticHealRequest {
        provider,
        registry,
        base_doc,
        page_id,
        user_prompt,
        selection,
        request_id,
        config,
        cancel,
        progress: &NoopProgressSink,
    })
    .await
}

/// Variant of `run_semantic_healing` that emits pure, runtime-independent `AiProgressEvent`s.
///
/// Prefer [`run_semantic_healing_request`] with [`SemanticHealRequest`] for new call sites;
/// this positional wrapper is preserved for backward compatibility across sibling crates.
#[allow(clippy::too_many_arguments)]
pub async fn run_semantic_healing_with_progress(
    provider: &dyn AiProviderPort,
    registry: &CatalogRegistry,
    base_doc: &ArchitectureDocument,
    page_id: &str,
    user_prompt: &str,
    selection: AiSelection,
    request_id: &str,
    config: &SemanticHealConfig,
    cancel: &dyn CancellationCheck,
    progress: &dyn AiProgressSink,
) -> Result<SemanticHealOutcome, AiError> {
    run_semantic_healing_request(SemanticHealRequest {
        provider,
        registry,
        base_doc,
        page_id,
        user_prompt,
        selection,
        request_id,
        config,
        cancel,
        progress,
    })
    .await
}

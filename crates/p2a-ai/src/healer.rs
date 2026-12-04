//! Bounded semantic self-healing loop (`AGENTS.md` §7.2 & §12).

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiImageAttachment, AiProviderPort, CancellationCheck, TokenUsage};
use p2a_schema::patch::PatchConflict;
use p2a_schema::{
    apply_topology_patch, AiSelection, ArchitectureDocument, PatchApplyOutcome, Severity,
    TopologyPatch, ValidationIssue, ValidationReport,
};
use p2a_security::Redactor;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::context::{select_catalog_hints, DEFAULT_MAX_CATALOG_HINTS};
use crate::error::{ai_error_codes, AiError};
use crate::parser::extract_and_parse_wire_patch;
use crate::progress::{AiProgressEvent, AiProgressSink, AiProgressStage, NoopProgressSink};
use crate::prompt::{build_completion_request, PromptBuildInput};

/// Hard ceiling on self-healing rounds (`AGENTS.md` §7.2).
pub const MAX_ALLOWED_HEAL_ROUNDS: u8 = 5;

/// Data-egress and multi-dimensional resource budget policy for AI calls (`refactor.md` §4 R7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiEgressPolicy {
    /// When `false`, remote cloud providers (`requires_network == true`) are strictly blocked.
    pub online_allowed: bool,
    /// Optional provider allowlist (empty means any provider satisfying `online_allowed`).
    #[serde(default)]
    pub allowed_providers: Vec<String>,
    /// Optional model allowlist (empty means any model).
    #[serde(default)]
    pub allowed_models: Vec<String>,
    /// Optional data-residency requirement (e.g. `"local-only"`, `"us"`, `"eu"`).
    #[serde(default)]
    pub data_residency: Option<String>,
    /// Hard maximum wire context payload size in bytes.
    pub max_context_bytes: usize,
    /// Cumulative token ceiling across all self-healing rounds in one request.
    pub max_total_tokens: u32,
}

impl Default for AiEgressPolicy {
    fn default() -> Self {
        Self {
            online_allowed: true,
            allowed_providers: Vec::new(),
            allowed_models: Vec::new(),
            data_residency: None,
            max_context_bytes: 256 * 1024,
            max_total_tokens: 32_768,
        }
    }
}

impl AiEgressPolicy {
    /// Strict local/offline-only policy forbidding any external cloud AI egress.
    pub fn offline_only() -> Self {
        Self {
            online_allowed: false,
            data_residency: Some("local-only".to_string()),
            ..Default::default()
        }
    }

    /// Validates that `provider` and requested `model` comply with this egress policy.
    pub fn check_provider(
        &self,
        provider: &dyn AiProviderPort,
        requested_model: Option<&str>,
    ) -> Result<(), AiError> {
        let caps = provider.capabilities();
        let pid = provider.provider_id();
        let model = requested_model.unwrap_or(&caps.model_id);
        let requires_online = caps.network_state == p2a_ports::NetworkState::OnlineRequired;

        if !self.online_allowed && requires_online {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::EGRESS_BLOCKED,
                message: format!(
                    "AI egress policy blocks online provider '{pid}' in offline-only mode"
                ),
            });
        }
        if self
            .data_residency
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("local-only"))
            && requires_online
        {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::EGRESS_BLOCKED,
                message: format!("data_residency=local-only blocks remote provider '{pid}'"),
            });
        }
        if !self.allowed_providers.is_empty()
            && !self
                .allowed_providers
                .iter()
                .any(|p| p.eq_ignore_ascii_case(pid))
        {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::EGRESS_BLOCKED,
                message: format!("provider '{pid}' is not in allowed_providers policy"),
            });
        }
        if !self.allowed_models.is_empty()
            && !self
                .allowed_models
                .iter()
                .any(|m| m.eq_ignore_ascii_case(model))
        {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::EGRESS_BLOCKED,
                message: format!("model '{model}' is not in allowed_models policy"),
            });
        }
        Ok(())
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
    pub traces: Vec<HealRoundTrace>,
    pub proposed_document: Option<ArchitectureDocument>,
    pub applied_patch: Option<TopologyPatch>,
    pub conflicts: Vec<PatchConflict>,
    pub validation: ValidationReport,
    pub last_raw_response_redacted: Option<String>,
    pub prompt_redactions: usize,
}

/// Runs bounded semantic generation/patching with strict wire firewalling, Edit Gate checks,
/// and domain + AWS validation. NEVER commits or writes to disk.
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
    run_semantic_healing_with_progress(
        provider,
        registry,
        base_doc,
        page_id,
        user_prompt,
        selection,
        request_id,
        config,
        cancel,
        &NoopProgressSink,
    )
    .await
}

/// Variant of `run_semantic_healing` that emits pure, runtime-independent `AiProgressEvent`s.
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
    let provider_id = provider.provider_id().to_string();
    let emit = |stage: AiProgressStage, round: u8, message: String| {
        progress.on_progress(AiProgressEvent {
            request_id: request_id.to_string(),
            provider: provider_id.clone(),
            stage,
            round,
            max_rounds: config.max_heal_rounds,
            message,
        });
    };

    if config.max_heal_rounds == 0 || config.max_heal_rounds > MAX_ALLOWED_HEAL_ROUNDS {
        return Err(AiError::InvalidInput {
            code: ai_error_codes::INVALID_CONFIG,
            message: format!(
                "max_heal_rounds must be in 1..={MAX_ALLOWED_HEAL_ROUNDS}, got {}",
                config.max_heal_rounds
            ),
        });
    }
    for img in &config.image_attachments {
        if let Err(reason) = img.validate() {
            emit(AiProgressStage::Failed, 0, reason.clone());
            return Err(AiError::InvalidInput {
                code: ai_error_codes::INVALID_IMAGE,
                message: reason,
            });
        }
    }
    config
        .egress_policy
        .check_provider(provider, config.model.as_deref())?;

    let hints = select_catalog_hints(
        registry,
        user_prompt,
        base_doc,
        page_id,
        &selection,
        config.max_catalog_hints,
    );
    let validator = ArchitectureValidator::new(registry);
    let redactor = Redactor::new();

    let mut feedback_errors: Vec<ValidationIssue> = Vec::new();
    let mut traces: Vec<HealRoundTrace> = Vec::new();
    let mut last_validation = ValidationReport::default();
    let mut last_raw_redacted: Option<String> = None;
    let mut last_model_id = config
        .model
        .clone()
        .unwrap_or_else(|| provider.capabilities().model_id);
    let mut prompt_redactions = 0usize;
    let mut cumulative_tokens: u32 = 0;

    for round in 1..=config.max_heal_rounds {
        if cancel.is_cancelled() {
            emit(
                AiProgressStage::Failed,
                round,
                "Operation cancelled".to_string(),
            );
            return Err(AiError::Cancelled);
        }
        if config.egress_policy.max_total_tokens > 0
            && cumulative_tokens >= config.egress_policy.max_total_tokens
        {
            let msg = format!(
                "cumulative AI token budget exhausted ({cumulative_tokens} >= {})",
                config.egress_policy.max_total_tokens
            );
            emit(AiProgressStage::Failed, round, msg.clone());
            return Err(AiError::InvalidInput {
                code: ai_error_codes::BUDGET_EXCEEDED,
                message: msg,
            });
        }

        let round_req_id = format!("{request_id}-r{round}");
        let (completion_req, redaction_report) = build_completion_request(PromptBuildInput {
            request_id: &round_req_id,
            model: config.model.clone(),
            user_prompt,
            document: base_doc,
            page_id,
            selection: selection.clone(),
            catalog_hints: hints.clone(),
            validation_errors: feedback_errors.clone(),
            heal_round: round,
            max_output_tokens: config.max_output_tokens,
            max_context_bytes: config.egress_policy.max_context_bytes,
            image_attachments: config.image_attachments.clone(),
        })?;
        if round == 1 {
            prompt_redactions = redaction_report.redacted_count;
        }

        if round > 1 {
            emit(
                AiProgressStage::SelfHealing,
                round,
                format!(
                    "Self-healing round {round}/{} with {}...",
                    config.max_heal_rounds, provider_id
                ),
            );
        }
        emit(
            AiProgressStage::CallingProvider,
            round,
            format!(
                "Calling {} (round {round}/{})...",
                provider_id, config.max_heal_rounds
            ),
        );

        let response = match provider.complete_structured(completion_req, cancel).await {
            Ok(resp) => resp,
            Err(source) => {
                emit(
                    AiProgressStage::Failed,
                    round,
                    format!("Provider {} failed: {}", provider_id, source.code),
                );
                return Err(AiError::Provider {
                    code: ai_error_codes::PROVIDER_ERROR,
                    source,
                });
            }
        };
        cumulative_tokens = cumulative_tokens
            .saturating_add(response.usage.input_tokens.unwrap_or(0))
            .saturating_add(response.usage.output_tokens.unwrap_or(0));
        last_model_id = response.model_id.clone();

        let (redacted_raw, _) = redactor.redact_text(&response.content);
        last_raw_redacted = Some(redacted_raw);

        emit(
            AiProgressStage::Parsing,
            round,
            format!(
                "Parsing structured topology patch (round {round}/{})...",
                config.max_heal_rounds
            ),
        );

        // 1. Wire firewall: strictly reject coordinates, waypoints, or Draw.io XML.
        let patch = match extract_and_parse_wire_patch(&response.content) {
            Ok(p) => p,
            Err(err) => {
                let issue = ValidationIssue {
                    code: err.code().to_string(),
                    severity: Severity::Error,
                    path: "$".to_string(),
                    message: err.to_string(),
                };
                last_validation = ValidationReport {
                    issues: vec![issue.clone()],
                };
                traces.push(HealRoundTrace {
                    round,
                    outcome: HealRoundOutcome::WireParseFailed,
                    error_count: 1,
                    warning_count: 0,
                    usage: response.usage,
                });
                feedback_errors = vec![issue];
                if round < config.max_heal_rounds {
                    emit(
                        AiProgressStage::SelfHealing,
                        round,
                        format!(
                            "Wire parser rejected output; scheduling self-healing round {}/{}...",
                            round + 1,
                            config.max_heal_rounds
                        ),
                    );
                }
                continue;
            }
        };

        // 2. Edit Gate: apply patch purely and detect stale fingerprint conflicts.
        let candidate = match apply_topology_patch(base_doc, &patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                traces.push(HealRoundTrace {
                    round,
                    outcome: HealRoundOutcome::EditGateConflict,
                    error_count: 1,
                    warning_count: 0,
                    usage: response.usage,
                });
                emit(
                    AiProgressStage::Failed,
                    round,
                    "Edit Gate conflict detected against base topology fingerprint".to_string(),
                );
                return Ok(SemanticHealOutcome {
                    status: SemanticHealStatus::Conflict,
                    provider_id: response.provider_id,
                    model_id: last_model_id,
                    request_id: request_id.to_string(),
                    rounds_used: round,
                    traces,
                    proposed_document: None,
                    applied_patch: Some(patch),
                    conflicts: vec![conflict],
                    validation: ValidationReport::default(),
                    last_raw_response_redacted: last_raw_redacted,
                    prompt_redactions,
                });
            }
            Err(err) => {
                let issue = ValidationIssue {
                    code: "AI_PATCH_APPLY_ERROR".to_string(),
                    severity: Severity::Error,
                    path: "$".to_string(),
                    message: err.to_string(),
                };
                last_validation = ValidationReport {
                    issues: vec![issue.clone()],
                };
                traces.push(HealRoundTrace {
                    round,
                    outcome: HealRoundOutcome::ValidationFailed,
                    error_count: 1,
                    warning_count: 0,
                    usage: response.usage,
                });
                feedback_errors = vec![issue];
                if round < config.max_heal_rounds {
                    emit(
                        AiProgressStage::SelfHealing,
                        round,
                        format!(
                            "Patch apply error; scheduling self-healing round {}/{}...",
                            round + 1,
                            config.max_heal_rounds
                        ),
                    );
                }
                continue;
            }
        };

        // 3. Domain + Catalog + AWS scope validation.
        emit(
            AiProgressStage::Validating,
            round,
            format!(
                "Validating AWS scopes and architecture rules (round {round}/{})...",
                config.max_heal_rounds
            ),
        );
        let val_report = validator.validate(&candidate, config.validator_options);
        let error_issues: Vec<ValidationIssue> = val_report
            .issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .cloned()
            .collect();
        let warning_count = val_report
            .issues
            .iter()
            .filter(|i| i.severity == Severity::Warning)
            .count();

        if error_issues.is_empty() {
            traces.push(HealRoundTrace {
                round,
                outcome: HealRoundOutcome::Passed,
                error_count: 0,
                warning_count,
                usage: response.usage,
            });
            return Ok(SemanticHealOutcome {
                status: SemanticHealStatus::ReadyForApproval,
                provider_id: response.provider_id,
                model_id: last_model_id,
                request_id: request_id.to_string(),
                rounds_used: round,
                traces,
                proposed_document: Some(candidate),
                applied_patch: Some(patch),
                conflicts: Vec::new(),
                validation: val_report,
                last_raw_response_redacted: last_raw_redacted,
                prompt_redactions,
            });
        }

        let err_count = error_issues.len();
        traces.push(HealRoundTrace {
            round,
            outcome: HealRoundOutcome::ValidationFailed,
            error_count: err_count,
            warning_count,
            usage: response.usage,
        });
        feedback_errors = error_issues.into_iter().take(12).collect();
        last_validation = val_report;
        if round < config.max_heal_rounds {
            emit(
                AiProgressStage::SelfHealing,
                round,
                format!(
                    "Found {err_count} validation error(s); preparing self-healing round {}/{}...",
                    round + 1,
                    config.max_heal_rounds
                ),
            );
        }
    }

    emit(
        AiProgressStage::Failed,
        config.max_heal_rounds,
        format!(
            "Validation still failing after {} round(s)",
            config.max_heal_rounds
        ),
    );

    Ok(SemanticHealOutcome {
        status: SemanticHealStatus::ValidationFailed,
        provider_id: provider.provider_id().to_string(),
        model_id: last_model_id,
        request_id: request_id.to_string(),
        rounds_used: config.max_heal_rounds,
        traces,
        proposed_document: None,
        applied_patch: None,
        conflicts: Vec::new(),
        validation: last_validation,
        last_raw_response_redacted: last_raw_redacted,
        prompt_redactions,
    })
}

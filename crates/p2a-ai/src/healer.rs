//! Bounded semantic self-healing loop (`AGENTS.md` §7.2 & §12).

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiImageAttachment, AiProviderPort, CancellationCheck, TokenUsage};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::model::{CatalogRef, ContainerKind, EdgeDirection, Node, NodeKind};
use p2a_schema::patch::{PatchConflict, TopologyOperation};
use p2a_schema::{
    apply_topology_patch, AiSelection, ArchitectureDocument, PatchApplyOutcome, Severity,
    TopologyPatch, ValidationIssue, ValidationReport,
};
use p2a_security::Redactor;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::context::{select_catalog_hints_for_request, DEFAULT_MAX_CATALOG_HINTS};
use crate::error::{ai_error_codes, AiError};
use crate::parser::extract_and_parse_wire_patch;
use crate::progress::{AiProgressEvent, AiProgressSink, AiProgressStage, NoopProgressSink};
use crate::prompt::{build_completion_request, PromptBuildInput};

/// Hard ceiling on self-healing rounds (`AGENTS.md` §7.2).
pub const MAX_ALLOWED_HEAL_ROUNDS: u8 = 5;

/// Diagnostic code emitted when a Vision reconstruction leaves a populated `component_group`
/// completely isolated with zero cross-group edges.
pub const AI_VISION_DISCONNECTED_GROUP_CODE: &str = "AI_VISION_DISCONNECTED_GROUP";

/// Diagnostic code emitted when a Vision reconstruction leaves a node with zero incident edges
/// on a diagram containing 4 or more nodes.
pub const AI_VISION_ISOLATED_NODE_CODE: &str = "AI_VISION_ISOLATED_NODE";

/// Diagnostic code emitted when a Vision reconstruction contains an AWS edge topology anomaly
/// (e.g. database fan-out to 3+ services, or governance/billing service sitting in front of edge ingress).
pub const AI_VISION_EDGE_SANITY_CODE: &str = "AI_VISION_EDGE_SANITY";

/// General Pass-2 prompt code used when auditing complex Vision diagrams (`>= 8` nodes and `>= 6` edges)
/// even when zero heuristic anomalies fired.
pub const AI_VISION_EDGE_AUDIT_CODE: &str = "AI_VISION_EDGE_AUDIT";

const VISION_MIN_CATALOG_HINTS: usize = 48;
const VISION_MIN_OUTPUT_TOKENS: u32 = 8192;

/// Summary of an isolated `component_group` detected during Vision connectivity audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectedComponentGroup {
    pub container_id: String,
    pub label: String,
    pub child_node_ids: Vec<String>,
}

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

    let has_images = !config.image_attachments.is_empty();
    let effective_max_hints = if has_images {
        config.max_catalog_hints.max(VISION_MIN_CATALOG_HINTS)
    } else {
        config.max_catalog_hints
    };
    let effective_max_output_tokens = if has_images {
        config.max_output_tokens.max(VISION_MIN_OUTPUT_TOKENS)
    } else {
        config.max_output_tokens
    };

    let hints = select_catalog_hints_for_request(
        registry,
        user_prompt,
        base_doc,
        page_id,
        &selection,
        effective_max_hints,
        has_images,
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
            max_output_tokens: effective_max_output_tokens,
            max_context_bytes: config.egress_policy.max_context_bytes,
            image_attachments: config.image_attachments.clone(),
            visual_edge_audit: false,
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
        let mut patch = match extract_and_parse_wire_patch(&response.content) {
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

        // 1b. Canonicalize AI catalog_refs against the active CatalogRegistry (fixes hallucinated
        // categories, missing asset paths, or abbreviated slugs before apply + validation).
        canonicalize_patch_catalog_refs(&mut patch, registry);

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
        let mut val_report = validator.validate(&candidate, config.validator_options);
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
            if has_images {
                let disconnected = find_disconnected_component_groups(&candidate, page_id);
                let isolated = find_isolated_vision_nodes(&candidate, page_id);
                let edge_anomalies = find_suspicious_aws_edge_anomalies(&candidate, page_id);

                let audit_issues = collect_vision_audit_issues(
                    &disconnected,
                    &isolated,
                    &edge_anomalies,
                    Severity::Error,
                );
                let is_complex_vision = candidate
                    .pages
                    .iter()
                    .find(|p| p.id == page_id)
                    .is_some_and(|p| p.topology.nodes.len() >= 8 && p.topology.edges.len() >= 6);

                let should_run_pass2 = round < config.max_heal_rounds
                    && (!audit_issues.is_empty() || is_complex_vision);

                let within_token_budget = config.egress_policy.max_total_tokens == 0
                    || cumulative_tokens < config.egress_policy.max_total_tokens;

                if should_run_pass2 && within_token_budget {
                    if cancel.is_cancelled() {
                        emit(
                            AiProgressStage::Failed,
                            round,
                            "Operation cancelled".to_string(),
                        );
                        return Err(AiError::Cancelled);
                    }

                    let round_pass2 = round + 1;
                    traces.push(HealRoundTrace {
                        round,
                        outcome: if audit_issues.is_empty() {
                            HealRoundOutcome::Passed
                        } else {
                            HealRoundOutcome::ValidationFailed
                        },
                        error_count: audit_issues.len(),
                        warning_count,
                        usage: response.usage,
                    });

                    let audit_progress_msg = if !disconnected.is_empty() {
                        let group_summary: Vec<String> = disconnected
                            .iter()
                            .map(|g| format!("{} ('{}')", g.container_id, g.label))
                            .collect();
                        format!(
                            "Pass 2 Visual Edge Audit: verifying arrows, T-junctions & isolated nodes against diagram image (disconnected groups: [{}])...",
                            group_summary.join(", ")
                        )
                    } else {
                        "Pass 2 Visual Edge Audit: verifying arrows, T-junctions & isolated nodes against diagram image...".to_string()
                    };
                    emit(AiProgressStage::SelfHealing, round, audit_progress_msg);

                    let pass2_issues = if !audit_issues.is_empty() {
                        audit_issues.into_iter().take(12).collect()
                    } else {
                        vec![ValidationIssue {
                            code: AI_VISION_EDGE_AUDIT_CODE.to_string(),
                            severity: Severity::Error,
                            path: "topology.edges".to_string(),
                            message: "Verify every edge, T-junction branch, source/target endpoint, and bidirectional arrow in topology.edges against the attached architecture image; emit surgical delete_edge/add_edge fixes or operations: [] if accurate.".to_string(),
                        }]
                    };

                    let pass2_req_id = format!("{request_id}-r{round_pass2}");
                    let pass2_req = build_completion_request(PromptBuildInput {
                        request_id: &pass2_req_id,
                        model: config.model.clone(),
                        user_prompt,
                        document: &candidate,
                        page_id,
                        selection: selection.clone(),
                        catalog_hints: hints.clone(),
                        validation_errors: pass2_issues,
                        heal_round: round_pass2,
                        max_output_tokens: effective_max_output_tokens,
                        max_context_bytes: config.egress_policy.max_context_bytes,
                        image_attachments: config.image_attachments.clone(),
                        visual_edge_audit: true,
                    });

                    if let Ok((completion_req_p2, _)) = pass2_req {
                        emit(
                            AiProgressStage::CallingProvider,
                            round_pass2,
                            format!(
                                "Calling {} for Pass 2 Visual Edge Audit (round {round_pass2}/{})...",
                                provider_id, config.max_heal_rounds
                            ),
                        );

                        if let Ok(pass2_resp) = provider
                            .complete_structured(completion_req_p2, cancel)
                            .await
                        {
                            last_model_id = pass2_resp.model_id.clone();
                            let (redacted_p2, _) = redactor.redact_text(&pass2_resp.content);
                            last_raw_redacted = Some(redacted_p2);

                            emit(
                                AiProgressStage::Parsing,
                                round_pass2,
                                format!(
                                    "Parsing Pass 2 Visual Edge Audit patch (round {round_pass2}/{})...",
                                    config.max_heal_rounds
                                ),
                            );

                            let pass2_applied: Result<
                                (ArchitectureDocument, TopologyPatch),
                                HealRoundOutcome,
                            > = match extract_and_parse_wire_patch(&pass2_resp.content) {
                                Ok(mut audit_patch) => {
                                    canonicalize_patch_catalog_refs(&mut audit_patch, registry);
                                    match apply_topology_patch(&candidate, &audit_patch) {
                                        Ok(PatchApplyOutcome::Applied { document, .. }) => {
                                            let mut combined = patch.clone();
                                            combined.operations.extend(audit_patch.operations);
                                            if !audit_patch.summary.trim().is_empty() {
                                                combined.summary = format!(
                                                    "{} (edge audit: {})",
                                                    combined.summary, audit_patch.summary
                                                );
                                            }
                                            Ok((*document, combined))
                                        }
                                        Ok(PatchApplyOutcome::Conflict { .. }) => {
                                            // Compatibility fallback: if provider returned a full replacement
                                            // patch targeting `base_doc` instead of a surgical delta on `candidate`,
                                            // accept it only if it preserves node count and passes validation.
                                            let pass1_node_count = candidate
                                                .pages
                                                .iter()
                                                .find(|p| p.id == page_id)
                                                .map_or(0, |p| p.topology.nodes.len());
                                            match apply_topology_patch(base_doc, &audit_patch) {
                                                Ok(PatchApplyOutcome::Applied {
                                                    document, ..
                                                }) if document
                                                    .pages
                                                    .iter()
                                                    .find(|p| p.id == page_id)
                                                    .is_some_and(|p| {
                                                        p.topology.nodes.len() >= pass1_node_count
                                                    }) =>
                                                {
                                                    Ok((*document, audit_patch))
                                                }
                                                _ => Err(HealRoundOutcome::EditGateConflict),
                                            }
                                        }
                                        Err(_) => Err(HealRoundOutcome::ValidationFailed),
                                    }
                                }
                                Err(_) => Err(HealRoundOutcome::WireParseFailed),
                            };

                            match pass2_applied {
                                Ok((audited_doc, combined_patch)) => {
                                    emit(
                                        AiProgressStage::Validating,
                                        round_pass2,
                                        format!(
                                            "Validating Pass 2 audited architecture (round {round_pass2}/{})...",
                                            config.max_heal_rounds
                                        ),
                                    );
                                    let mut audited_val =
                                        validator.validate(&audited_doc, config.validator_options);
                                    let audited_err_count = audited_val
                                        .issues
                                        .iter()
                                        .filter(|i| i.severity == Severity::Error)
                                        .count();
                                    let audited_warn_count = audited_val
                                        .issues
                                        .iter()
                                        .filter(|i| i.severity == Severity::Warning)
                                        .count();

                                    if audited_err_count == 0 {
                                        let rem_disconnected = find_disconnected_component_groups(
                                            &audited_doc,
                                            page_id,
                                        );
                                        let rem_isolated =
                                            find_isolated_vision_nodes(&audited_doc, page_id);
                                        let rem_anomalies = find_suspicious_aws_edge_anomalies(
                                            &audited_doc,
                                            page_id,
                                        );
                                        audited_val.issues.extend(collect_vision_audit_issues(
                                            &rem_disconnected,
                                            &rem_isolated,
                                            &rem_anomalies,
                                            Severity::Warning,
                                        ));
                                        let final_warn_count = audited_val
                                            .issues
                                            .iter()
                                            .filter(|i| i.severity == Severity::Warning)
                                            .count();
                                        traces.push(HealRoundTrace {
                                            round: round_pass2,
                                            outcome: HealRoundOutcome::Passed,
                                            error_count: 0,
                                            warning_count: final_warn_count,
                                            usage: pass2_resp.usage,
                                        });
                                        return Ok(SemanticHealOutcome {
                                            status: SemanticHealStatus::ReadyForApproval,
                                            provider_id: pass2_resp.provider_id,
                                            model_id: last_model_id,
                                            request_id: request_id.to_string(),
                                            rounds_used: round_pass2,
                                            traces,
                                            proposed_document: Some(audited_doc),
                                            applied_patch: Some(combined_patch),
                                            conflicts: Vec::new(),
                                            validation: audited_val,
                                            last_raw_response_redacted: last_raw_redacted,
                                            prompt_redactions,
                                        });
                                    }

                                    // Pass 2 introduced validation errors -> graceful fallback to valid Pass 1!
                                    traces.push(HealRoundTrace {
                                        round: round_pass2,
                                        outcome: HealRoundOutcome::ValidationFailed,
                                        error_count: audited_err_count,
                                        warning_count: audited_warn_count,
                                        usage: pass2_resp.usage,
                                    });
                                }
                                Err(fail_outcome) => {
                                    // Pass 2 parse/apply/conflict failure -> graceful fallback to valid Pass 1!
                                    traces.push(HealRoundTrace {
                                        round: round_pass2,
                                        outcome: fail_outcome,
                                        error_count: 1,
                                        warning_count: 0,
                                        usage: pass2_resp.usage,
                                    });
                                }
                            }

                            // Graceful Fallback Safety: return valid Pass-1 candidate with non-blocking warnings.
                            val_report.issues.extend(collect_vision_audit_issues(
                                &disconnected,
                                &isolated,
                                &edge_anomalies,
                                Severity::Warning,
                            ));
                            return Ok(SemanticHealOutcome {
                                status: SemanticHealStatus::ReadyForApproval,
                                provider_id: response.provider_id,
                                model_id: last_model_id,
                                request_id: request_id.to_string(),
                                rounds_used: round_pass2,
                                traces,
                                proposed_document: Some(candidate),
                                applied_patch: Some(patch),
                                conflicts: Vec::new(),
                                validation: val_report,
                                last_raw_response_redacted: last_raw_redacted,
                                prompt_redactions,
                            });
                        }
                    }

                    // Pass-2 request build or provider error -> graceful fallback to valid Pass 1!
                    val_report.issues.extend(collect_vision_audit_issues(
                        &disconnected,
                        &isolated,
                        &edge_anomalies,
                        Severity::Warning,
                    ));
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

                // No Pass 2 needed or remaining rounds == 0: surface any Vision heuristics as non-blocking warnings.
                val_report.issues.extend(collect_vision_audit_issues(
                    &disconnected,
                    &isolated,
                    &edge_anomalies,
                    Severity::Warning,
                ));
            }

            let final_warning_count = val_report
                .issues
                .iter()
                .filter(|i| i.severity == Severity::Warning)
                .count();
            traces.push(HealRoundTrace {
                round,
                outcome: HealRoundOutcome::Passed,
                error_count: 0,
                warning_count: final_warning_count,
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

/// Canonicalizes `catalog_ref` fields on `AddNode` and `UpdateNode` operations inside `patch`
/// against the active `CatalogRegistry` via `CatalogRegistry::resolve_smart_with_subtitle`.
///
/// Fixes hallucinated category names (e.g. `security-identity` vs `security-identity-compliance`),
/// abbreviated slugs (`s3`, `cur`, `sdk`), subtitle-disambiguated resources (`Container image` ->
/// `resource:containers:amazon-elastic-container-registry-image`), and missing `asset` paths prior
/// to `apply_topology_patch` and validation. Pure and deterministic; never invents entries not
/// present in `registry`.
pub fn canonicalize_patch_catalog_refs(patch: &mut TopologyPatch, registry: &CatalogRegistry) {
    for op in &mut patch.operations {
        match op {
            TopologyOperation::AddNode { node } => {
                let (entry_id, slug, existing_aliases, existing_hash) =
                    match node.catalog_ref.as_ref() {
                        Some(cref) => (
                            Some(cref.entry_id.as_str()),
                            Some(cref.slug.as_str()),
                            cref.aliases.clone(),
                            cref.catalog_content_hash.clone(),
                        ),
                        None => (None, None, Vec::new(), None),
                    };
                let resolved = registry.resolve_smart_with_subtitle(
                    entry_id,
                    slug,
                    &node.label,
                    node.subtitle.as_deref(),
                );
                if let Some(entry) = resolved {
                    node.catalog_ref = Some(build_canonical_catalog_ref(
                        entry,
                        existing_aliases,
                        existing_hash,
                    ));
                    if let Some(inferred_kind) = inferred_node_kind_for_catalog_entry(entry) {
                        node.kind = inferred_kind;
                    }
                }
            }
            TopologyOperation::UpdateNode { changes, .. } => {
                let label_ref = changes.label.as_deref().unwrap_or("");
                let subtitle_ref = changes.subtitle.as_ref().and_then(|opt| opt.as_deref());
                match &mut changes.catalog_ref {
                    Some(Some(cref)) => {
                        let resolved = registry.resolve_smart_with_subtitle(
                            Some(cref.entry_id.as_str()),
                            Some(cref.slug.as_str()),
                            label_ref,
                            subtitle_ref,
                        );
                        if let Some(entry) = resolved {
                            let aliases = std::mem::take(&mut cref.aliases);
                            let hash = cref.catalog_content_hash.take();
                            *cref = build_canonical_catalog_ref(entry, aliases, hash);
                            if let Some(inferred_kind) = inferred_node_kind_for_catalog_entry(entry)
                            {
                                changes.kind = Some(inferred_kind);
                            }
                        }
                    }
                    Some(None) => {
                        // Explicit clear requested by patch; do not re-populate.
                    }
                    None => {
                        if changes.label.is_some() || subtitle_ref.is_some() {
                            if let Some(entry) = registry.resolve_smart_with_subtitle(
                                None,
                                None,
                                label_ref,
                                subtitle_ref,
                            ) {
                                changes.catalog_ref = Some(Some(build_canonical_catalog_ref(
                                    entry,
                                    Vec::new(),
                                    None,
                                )));
                                if let Some(inferred_kind) =
                                    inferred_node_kind_for_catalog_entry(entry)
                                {
                                    changes.kind = Some(inferred_kind);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn inferred_node_kind_for_catalog_entry(entry: &CatalogIconEntry) -> Option<NodeKind> {
    if entry.id == "resource:containers:amazon-elastic-container-registry-image"
        || entry.slug == "amazon-elastic-container-registry-image"
    {
        Some(NodeKind::Resource)
    } else if entry.id == "resource:general-icons:users" || entry.slug == "users" {
        Some(NodeKind::Actor)
    } else {
        None
    }
}

fn build_canonical_catalog_ref(
    entry: &CatalogIconEntry,
    aliases: Vec<String>,
    catalog_content_hash: Option<String>,
) -> CatalogRef {
    CatalogRef {
        catalog_id: "aws-icons".to_string(),
        entry_id: entry.id.clone(),
        kind: entry.kind,
        category: entry.category.clone(),
        slug: entry.slug.clone(),
        asset: Some(entry.asset.clone()),
        service_entry_id: entry.service_entry_id.clone(),
        aliases,
        catalog_content_hash,
    }
}

/// Pure deterministic Vision connectivity audit helper.
///
/// When a page has `>= 2` containers that hold nodes, returns every `component_group` containing
/// `>= 1` node whose entire subtree (container ID + descendant container IDs + descendant node IDs)
/// has ZERO edges connecting to any node or container outside that subtree.
pub fn find_disconnected_component_groups(
    doc: &ArchitectureDocument,
    page_id: &str,
) -> Vec<DisconnectedComponentGroup> {
    let Some(page) = doc.pages.iter().find(|p| p.id == page_id) else {
        return Vec::new();
    };

    let mut child_containers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut direct_nodes: BTreeMap<&str, Vec<&str>> = BTreeMap::new();

    for container in &page.topology.containers {
        if let Some(parent_id) = container.parent.as_deref() {
            child_containers
                .entry(parent_id)
                .or_default()
                .push(container.id.as_str());
        }
    }
    for node in &page.topology.nodes {
        if let Some(parent_id) = node.parent.as_deref() {
            direct_nodes
                .entry(parent_id)
                .or_default()
                .push(node.id.as_str());
        }
    }

    let containers_holding_nodes = page
        .topology
        .containers
        .iter()
        .filter(|c| {
            direct_nodes
                .get(c.id.as_str())
                .is_some_and(|nodes| !nodes.is_empty())
        })
        .count();
    if containers_holding_nodes < 2 {
        return Vec::new();
    }

    let mut disconnected = Vec::new();
    for container in &page.topology.containers {
        if container.kind != ContainerKind::ComponentGroup {
            continue;
        }

        // Collect entire subtree: container ID + descendant container IDs + descendant node IDs.
        let mut subtree_containers: BTreeSet<&str> = BTreeSet::new();
        let mut stack: Vec<&str> = vec![container.id.as_str()];
        while let Some(curr) = stack.pop() {
            if subtree_containers.insert(curr) {
                if let Some(children) = child_containers.get(curr) {
                    for &child in children {
                        stack.push(child);
                    }
                }
            }
        }

        let mut subtree_ids: BTreeSet<&str> = subtree_containers.clone();
        let mut child_node_ids: Vec<String> = Vec::new();
        for &cid in &subtree_containers {
            if let Some(nodes) = direct_nodes.get(cid) {
                for &nid in nodes {
                    subtree_ids.insert(nid);
                    child_node_ids.push(nid.to_string());
                }
            }
        }

        if child_node_ids.is_empty() {
            continue;
        }
        child_node_ids.sort();

        let has_cross_boundary_edge = page.topology.edges.iter().any(|edge| {
            let from_in = subtree_ids.contains(edge.from.as_str());
            let to_in = subtree_ids.contains(edge.to.as_str());
            from_in != to_in
        });

        if !has_cross_boundary_edge {
            disconnected.push(DisconnectedComponentGroup {
                container_id: container.id.clone(),
                label: container.label.clone(),
                child_node_ids,
            });
        }
    }

    disconnected.sort_by(|a, b| a.container_id.cmp(&b.container_id));
    disconnected
}

fn build_disconnected_group_issues(
    disconnected: &[DisconnectedComponentGroup],
    severity: Severity,
) -> Vec<ValidationIssue> {
    disconnected
        .iter()
        .map(|g| ValidationIssue {
            code: AI_VISION_DISCONNECTED_GROUP_CODE.to_string(),
            severity,
            path: format!("topology.containers.{}", g.container_id),
            message: format!(
                "component_group '{}' (label: '{}', child nodes: [{}]) has zero edges connecting to any node or container outside this group; re-check the attached image for missed cross-group arrows, branched T-junctions, or container-border connectors",
                g.container_id,
                g.label,
                g.child_node_ids.join(", ")
            ),
        })
        .collect()
}

/// Pure deterministic Vision audit helper detecting isolated nodes with zero incident edges.
///
/// Returns `(node_id, label, parent_container)` sorted by `node_id` for every node that is not
/// referenced by any edge (`from` or `to`) when `page.topology.nodes.len() >= 4`.
pub fn find_isolated_vision_nodes(
    doc: &ArchitectureDocument,
    page_id: &str,
) -> Vec<(String, String, Option<String>)> {
    let Some(page) = doc.pages.iter().find(|p| p.id == page_id) else {
        return Vec::new();
    };
    if page.topology.nodes.len() < 4 {
        return Vec::new();
    }

    let mut touched_nodes: BTreeSet<&str> = BTreeSet::new();
    for edge in &page.topology.edges {
        touched_nodes.insert(edge.from.as_str());
        touched_nodes.insert(edge.to.as_str());
    }

    let mut isolated: Vec<(String, String, Option<String>)> = page
        .topology
        .nodes
        .iter()
        .filter(|node| !touched_nodes.contains(node.id.as_str()))
        .map(|node| (node.id.clone(), node.label.clone(), node.parent.clone()))
        .collect();
    isolated.sort_by(|a, b| a.0.cmp(&b.0));
    isolated
}

fn build_isolated_node_issues(
    isolated: &[(String, String, Option<String>)],
    severity: Severity,
) -> Vec<ValidationIssue> {
    isolated
        .iter()
        .map(|(node_id, label, parent)| {
            let parent_desc = parent
                .as_deref()
                .map(|p| format!(", parent: '{p}'"))
                .unwrap_or_default();
            ValidationIssue {
                code: AI_VISION_ISOLATED_NODE_CODE.to_string(),
                severity,
                path: format!("topology.nodes.{node_id}"),
                message: format!(
                    "node '{node_id}' (label: '{label}'{parent_desc}) has zero incident edges; re-check the attached diagram image for missed incoming or outgoing arrows connected to this node"
                ),
            }
        })
        .collect()
}

/// Pure deterministic AWS semantic edge sanity audit helper for Vision reconstructions.
///
/// Checks:
/// 1. Database/table multi-target fan-out: flags database nodes (`dynamodb`, `rds`, `aurora`,
///    `neptune`, `elasticache`, `redshift`) that are the `from` of `>= 3` outgoing `OneWay` edges
///    pointing to distinct compute/API/application targets (excluding other storage/backup targets).
/// 2. Governance/monitoring/billing in front of Edge/CDN ingress: flags governance/monitoring/billing
///    nodes (`aws-config`, `cloudwatch`, `cloudtrail`, `cost-and-usage-report`) that either emit an
///    outgoing edge into an edge/ingress service (`cloudfront`, `route-53`, `waf`, `api-gateway`) OR
///    receive an incoming edge directly from an `Actor` (`users`).
pub fn find_suspicious_aws_edge_anomalies(
    doc: &ArchitectureDocument,
    page_id: &str,
) -> Vec<ValidationIssue> {
    let Some(page) = doc.pages.iter().find(|p| p.id == page_id) else {
        return Vec::new();
    };

    let nodes_by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();

    let mut issues = Vec::new();

    // 1. Database/table multi-target fan-out check (>= 3 distinct non-storage/backup OneWay targets).
    for node in &page.topology.nodes {
        if !is_database_node(node) {
            continue;
        }
        let mut fanout_targets: BTreeSet<&str> = BTreeSet::new();
        for edge in &page.topology.edges {
            if edge.from != node.id || edge.direction != EdgeDirection::OneWay || edge.to == node.id
            {
                continue;
            }
            if let Some(target_node) = nodes_by_id.get(edge.to.as_str()) {
                if is_storage_or_backup_node(target_node) {
                    continue;
                }
            }
            fanout_targets.insert(edge.to.as_str());
        }
        if fanout_targets.len() >= 3 {
            let targets_joined: Vec<&str> = fanout_targets.into_iter().collect();
            issues.push(ValidationIssue {
                code: AI_VISION_EDGE_SANITY_CODE.to_string(),
                severity: Severity::Warning,
                path: format!("topology.nodes.{}", node.id),
                message: format!(
                    "database node '{}' (label: '{}') has {} outgoing one_way edges to distinct services [{}]; databases rarely initiate fan-out calls to 3+ services — verify in the attached image whether an adjacent API/orchestrator node (such as AWS AppSync, API Gateway, or AWS Lambda) is the true arrow origin",
                    node.id,
                    node.label,
                    targets_joined.len(),
                    targets_joined.join(", ")
                ),
            });
        }
    }

    // 2. Governance/Config in front of Edge/CDN ingress OR receiving direct edge from Actor (`users`).
    for edge in &page.topology.edges {
        let Some(from_node) = nodes_by_id.get(edge.from.as_str()).copied() else {
            continue;
        };
        let Some(to_node) = nodes_by_id.get(edge.to.as_str()).copied() else {
            continue;
        };

        if is_governance_monitoring_billing_node(from_node) && is_edge_ingress_node(to_node) {
            issues.push(ValidationIssue {
                code: AI_VISION_EDGE_SANITY_CODE.to_string(),
                severity: Severity::Warning,
                path: format!("topology.edges.{}", edge.id),
                message: format!(
                    "edge '{}' connects governance/monitoring/billing node '{}' ('{}') into edge/ingress service '{}' ('{}'); re-check this arrow's real endpoints in the attached image",
                    edge.id, from_node.id, from_node.label, to_node.id, to_node.label
                ),
            });
        }

        if is_actor_users_node(from_node) && is_governance_monitoring_billing_node(to_node) {
            issues.push(ValidationIssue {
                code: AI_VISION_EDGE_SANITY_CODE.to_string(),
                severity: Severity::Warning,
                path: format!("topology.edges.{}", edge.id),
                message: format!(
                    "edge '{}' connects actor '{}' ('{}') directly to governance/monitoring/billing node '{}' ('{}'); re-check this arrow's real endpoints in the attached image (users typically enter via CloudFront, Route 53, WAF, or API Gateway)",
                    edge.id, from_node.id, from_node.label, to_node.id, to_node.label
                ),
            });
        }
    }

    issues.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.message.cmp(&b.message)));
    issues
}

fn collect_vision_audit_issues(
    disconnected: &[DisconnectedComponentGroup],
    isolated: &[(String, String, Option<String>)],
    edge_anomalies: &[ValidationIssue],
    severity: Severity,
) -> Vec<ValidationIssue> {
    let mut out = Vec::with_capacity(disconnected.len() + isolated.len() + edge_anomalies.len());
    out.extend(build_disconnected_group_issues(disconnected, severity));
    out.extend(build_isolated_node_issues(isolated, severity));
    out.extend(edge_anomalies.iter().cloned().map(|mut issue| {
        issue.severity = severity;
        issue
    }));
    out
}

fn node_identity_tokens(node: &Node) -> (String, String, String) {
    let entry_id = node
        .catalog_ref
        .as_ref()
        .map(|c| c.entry_id.to_ascii_lowercase())
        .unwrap_or_default();
    let slug = node
        .catalog_ref
        .as_ref()
        .map(|c| c.slug.to_ascii_lowercase())
        .unwrap_or_default();
    let label = node.label.to_ascii_lowercase();
    (entry_id, slug, label)
}

fn is_database_node(node: &Node) -> bool {
    if node.kind == NodeKind::Database {
        return true;
    }
    let (entry_id, slug, label) = node_identity_tokens(node);
    const DB_KEYWORDS: &[&str] = &[
        "dynamodb",
        "rds",
        "aurora",
        "neptune",
        "elasticache",
        "redshift",
    ];
    DB_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw) || contains_ascii_word(&label, kw))
}

fn is_storage_or_backup_node(node: &Node) -> bool {
    if is_database_node(node) {
        return true;
    }
    let (entry_id, slug, label) = node_identity_tokens(node);
    const STORAGE_KEYWORDS: &[&str] = &[
        "simple-storage-service",
        "glacier",
        "aws-backup",
        "storage-gateway",
        "elastic-file-system",
        "fsx",
    ];
    STORAGE_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw))
        || contains_ascii_word(&label, "s3")
        || contains_ascii_word(&label, "backup")
        || contains_ascii_word(&label, "glacier")
        || contains_ascii_word(&label, "efs")
        || contains_ascii_word(&label, "fsx")
}

fn is_governance_monitoring_billing_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    const GOV_REF_KEYWORDS: &[&str] = &[
        "aws-config",
        "cloudwatch",
        "cloudtrail",
        "cost-and-usage-report",
    ];
    if GOV_REF_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw))
    {
        return true;
    }
    label.contains("aws config")
        || label.contains("cloudwatch")
        || label.contains("cloudtrail")
        || label.contains("cost and usage report")
        || label.contains("cost & usage report")
}

fn is_edge_ingress_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    const INGRESS_REF_KEYWORDS: &[&str] = &["cloudfront", "route-53", "aws-waf", "api-gateway"];
    if INGRESS_REF_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw))
    {
        return true;
    }
    label.contains("cloudfront")
        || label.contains("route 53")
        || label.contains("route53")
        || contains_ascii_word(&label, "waf")
        || label.contains("api gateway")
}

fn is_actor_users_node(node: &Node) -> bool {
    if node.kind == NodeKind::Actor {
        return true;
    }
    let (entry_id, slug, label) = node_identity_tokens(node);
    entry_id == "resource:general-icons:users"
        || slug == "users"
        || contains_ascii_word(&label, "users")
}

fn contains_ascii_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = abs + nlen == bytes.len() || !bytes[abs + nlen].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

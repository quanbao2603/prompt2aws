//! Pass-2 Visual Edge Audit for Vision-based diagram reconstructions (`R11` cancellation & token accounting).

use p2a_ports::{AiCompletionResponse, PortErrorCategory};
use p2a_schema::{
    apply_topology_patch, ArchitectureDocument, PatchApplyOutcome, Severity, TopologyPatch,
    ValidationIssue, ValidationReport,
};

use crate::error::AiError;
use crate::healer::catalog_canonicalize::canonicalize_patch_catalog_refs;
use crate::healer::topology_hygiene::{
    normalize_ai_topology_patch, HygieneContext, HygieneMode, NormalizationReport,
};
use crate::healer::vision_heuristics::{
    collect_vision_audit_issues, find_disconnected_component_groups, find_isolated_vision_nodes,
    find_suspicious_aws_edge_anomalies, DisconnectedComponentGroup, AI_VISION_EDGE_AUDIT_CODE,
};
use crate::healer::{
    usage_token_count, HealLoopState, HealRoundOutcome, HealRoundTrace, HealRunCtx, Pass1Candidate,
    ReadyOutcomeInput, SemanticHealOutcome, SemanticHealStatus,
};
use crate::parser::extract_and_parse_wire_patch;
use crate::progress::{complete_structured_with_progress, AiProgressStage};
use crate::prompt::{build_completion_request, PromptBuildInput};

pub(crate) enum VisionAuditResult {
    /// Pass 2 executed (either succeeded or fell back cleanly to the validated Pass-1 candidate).
    Finalized(Box<SemanticHealOutcome>),
    /// Pass 2 was skipped (not needed or token/round budget exhausted); return Pass 1 with warnings.
    UsePass1(Box<Pass1Candidate>),
}

struct VisionHeuristicsSnapshot {
    disconnected: Vec<DisconnectedComponentGroup>,
    isolated: Vec<(String, String, Option<String>)>,
    edge_anomalies: Vec<ValidationIssue>,
}

impl VisionHeuristicsSnapshot {
    fn analyze(doc: &ArchitectureDocument, page_id: &str) -> Self {
        Self {
            disconnected: find_disconnected_component_groups(doc, page_id),
            isolated: find_isolated_vision_nodes(doc, page_id),
            edge_anomalies: find_suspicious_aws_edge_anomalies(doc, page_id),
        }
    }

    fn collect_issues(&self, severity: Severity) -> Vec<ValidationIssue> {
        collect_vision_audit_issues(
            &self.disconnected,
            &self.isolated,
            &self.edge_anomalies,
            severity,
        )
    }

    fn total_issue_count(&self) -> usize {
        self.disconnected.len() + self.isolated.len() + self.edge_anomalies.len()
    }

    fn progress_message(&self) -> String {
        if !self.disconnected.is_empty() {
            let group_summary: Vec<String> = self
                .disconnected
                .iter()
                .map(|g| format!("{} ('{}')", g.container_id, g.label))
                .collect();
            format!(
                "Pass 2 Visual Edge Audit: verifying arrows, T-junctions & isolated nodes against diagram image (disconnected groups: [{}])...",
                group_summary.join(", ")
            )
        } else {
            "Pass 2 Visual Edge Audit: verifying arrows, T-junctions & isolated nodes against diagram image...".to_string()
        }
    }
}

/// Evaluates Vision connectivity & AWS edge heuristics on a valid Pass-1 candidate and runs
/// an optional bounded Pass-2 surgical Visual Edge Audit when eligible.
pub(crate) async fn run_vision_audit_if_needed(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    mut pass1: Pass1Candidate,
) -> Result<VisionAuditResult, AiError> {
    let snapshot = VisionHeuristicsSnapshot::analyze(&pass1.candidate, ctx.page_id);
    let audit_issues = snapshot.collect_issues(Severity::Error);
    let is_complex_vision = pass1
        .candidate
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .is_some_and(|p| p.topology.nodes.len() >= 8 && p.topology.edges.len() >= 6);

    let should_run_pass2 =
        pass1.round < ctx.config.max_heal_rounds && (!audit_issues.is_empty() || is_complex_vision);
    let within_token_budget = ctx.config.egress_policy.max_total_tokens == 0
        || state.cumulative_tokens < ctx.config.egress_policy.max_total_tokens;

    if !(should_run_pass2 && within_token_budget) {
        pass1
            .val_report
            .issues
            .extend(snapshot.collect_issues(Severity::Warning));
        return Ok(VisionAuditResult::UsePass1(Box::new(pass1)));
    }

    if ctx.cancel.is_cancelled() {
        ctx.emit(
            AiProgressStage::Failed,
            pass1.round,
            "Operation cancelled".to_string(),
        );
        return Err(AiError::Cancelled);
    }

    let round_pass2 = pass1.round + 1;
    state.traces.push(HealRoundTrace {
        round: pass1.round,
        outcome: if audit_issues.is_empty() {
            HealRoundOutcome::Passed
        } else {
            HealRoundOutcome::ValidationFailed
        },
        error_count: audit_issues.len(),
        warning_count: pass1.warning_count,
        usage: pass1.usage.clone(),
    });
    ctx.emit(
        AiProgressStage::SelfHealing,
        pass1.round,
        snapshot.progress_message(),
    );

    let Some(pass2_resp) =
        call_pass2_provider(ctx, &pass1.candidate, round_pass2, audit_issues).await?
    else {
        let outcome = build_pass1_fallback_outcome(ctx, state, pass1, &snapshot, false);
        return Ok(VisionAuditResult::Finalized(Box::new(outcome)));
    };

    let outcome = evaluate_pass2_response(ctx, state, pass1, &snapshot, round_pass2, pass2_resp);
    Ok(VisionAuditResult::Finalized(Box::new(outcome)))
}

async fn call_pass2_provider(
    ctx: &HealRunCtx<'_>,
    candidate: &ArchitectureDocument,
    round_pass2: u8,
    audit_issues: Vec<ValidationIssue>,
) -> Result<Option<AiCompletionResponse>, AiError> {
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

    let pass2_req_id = format!("{}-r{round_pass2}", ctx.request_id);
    let pass2_req = build_completion_request(PromptBuildInput {
        request_id: &pass2_req_id,
        model: ctx.config.model.clone(),
        user_prompt: ctx.user_prompt,
        document: candidate,
        page_id: ctx.page_id,
        selection: ctx.selection.clone(),
        catalog_hints: ctx.hints.clone(),
        validation_errors: pass2_issues,
        heal_round: round_pass2,
        max_output_tokens: ctx.effective_max_output_tokens,
        max_context_bytes: ctx.config.egress_policy.max_context_bytes,
        image_attachments: ctx.config.image_attachments.clone(),
        visual_edge_audit: true,
    });

    let Ok((completion_req_p2, _)) = pass2_req else {
        return Ok(None);
    };
    if ctx.cancel.is_cancelled() {
        ctx.emit(
            AiProgressStage::Failed,
            round_pass2,
            "Operation cancelled".to_string(),
        );
        return Err(AiError::Cancelled);
    }

    ctx.emit(
        AiProgressStage::CallingProvider,
        round_pass2,
        format!(
            "Calling {} for Pass 2 Visual Edge Audit (round {round_pass2}/{})...",
            ctx.provider_id, ctx.config.max_heal_rounds
        ),
    );

    match complete_structured_with_progress(
        ctx.provider,
        completion_req_p2,
        ctx.request_id,
        ctx.cancel,
        ctx.progress,
        round_pass2,
        ctx.config.max_heal_rounds,
    )
    .await
    {
        Err(source)
            if source.category == PortErrorCategory::Cancelled || ctx.cancel.is_cancelled() =>
        {
            ctx.emit(
                AiProgressStage::Failed,
                round_pass2,
                "Operation cancelled".to_string(),
            );
            Err(AiError::Cancelled)
        }
        Err(_) => {
            // Non-cancellation provider error on optional Pass-2 audit -> graceful fallback to valid Pass 1!
            Ok(None)
        }
        Ok(resp) => {
            if ctx.cancel.is_cancelled() {
                ctx.emit(
                    AiProgressStage::Failed,
                    round_pass2,
                    "Operation cancelled".to_string(),
                );
                return Err(AiError::Cancelled);
            }
            Ok(Some(resp))
        }
    }
}

fn evaluate_pass2_response(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    pass1: Pass1Candidate,
    snapshot: &VisionHeuristicsSnapshot,
    round_pass2: u8,
    pass2_resp: AiCompletionResponse,
) -> SemanticHealOutcome {
    state.cumulative_tokens = state
        .cumulative_tokens
        .saturating_add(usage_token_count(&pass2_resp.usage));
    state.last_model_id = pass2_resp.model_id.clone();
    let (redacted_p2, _) = ctx.redactor.redact_text(&pass2_resp.content);
    state.last_raw_redacted = Some(redacted_p2);

    ctx.emit(
        AiProgressStage::Parsing,
        round_pass2,
        format!(
            "Parsing Pass 2 Visual Edge Audit patch (round {round_pass2}/{})...",
            ctx.config.max_heal_rounds
        ),
    );

    match apply_pass2_patch(ctx, &pass1.candidate, &pass1.patch, &pass2_resp.content) {
        Ok((audited_doc, combined_patch, pass2_norm)) => {
            ctx.emit(
                AiProgressStage::Validating,
                round_pass2,
                format!(
                    "Validating Pass 2 audited architecture (round {round_pass2}/{})...",
                    ctx.config.max_heal_rounds
                ),
            );
            let mut audited_val = ctx
                .validator
                .validate(&audited_doc, ctx.config.validator_options);
            let (err_count, warn_count) = count_validation_severities(&audited_val);

            let (pass1_node_count, pass1_container_count, pass1_edge_count) =
                page_element_counts(&pass1.candidate, ctx.page_id);
            let (audited_node_count, audited_container_count, audited_edge_count) =
                page_element_counts(&audited_doc, ctx.page_id);

            if err_count == 0 {
                let rem = VisionHeuristicsSnapshot::analyze(&audited_doc, ctx.page_id);
                let edges_preserved =
                    snapshot.total_issue_count() > 0 || audited_edge_count >= pass1_edge_count;
                let non_regression = audited_node_count >= pass1_node_count
                    && audited_container_count >= pass1_container_count
                    && rem.total_issue_count() <= snapshot.total_issue_count()
                    && edges_preserved;

                if non_regression {
                    audited_val
                        .issues
                        .extend(rem.collect_issues(Severity::Warning));
                    let final_warn_count = count_validation_severities(&audited_val).1;
                    state.traces.push(HealRoundTrace {
                        round: round_pass2,
                        outcome: HealRoundOutcome::Passed,
                        error_count: 0,
                        warning_count: final_warn_count,
                        usage: pass2_resp.usage,
                    });
                    let mut merged_norm = pass1.norm_report.clone();
                    merged_norm.merge_from(pass2_norm);
                    let mut outcome = state.take_ready_outcome(ReadyOutcomeInput {
                        provider_id: pass2_resp.provider_id,
                        request_id: ctx.request_id,
                        rounds_used: round_pass2,
                        document: audited_doc,
                        patch: combined_patch,
                        validation: audited_val,
                        normalization_report: Some(merged_norm),
                    });
                    outcome.pass1_document = Some(pass1.candidate);
                    return outcome;
                }

                // Pass 2 regressed node/container counts or heuristic issues -> fall back to Pass 1!
                state.traces.push(HealRoundTrace {
                    round: round_pass2,
                    outcome: HealRoundOutcome::ValidationFailed,
                    error_count: 1,
                    warning_count: warn_count,
                    usage: pass2_resp.usage,
                });
            } else {
                // Pass 2 introduced validation errors -> graceful fallback to valid Pass 1!
                state.traces.push(HealRoundTrace {
                    round: round_pass2,
                    outcome: HealRoundOutcome::ValidationFailed,
                    error_count: err_count,
                    warning_count: warn_count,
                    usage: pass2_resp.usage,
                });
            }
        }
        Err(fail_outcome) => {
            // Pass 2 parse/apply/conflict failure -> graceful fallback to valid Pass 1!
            state.traces.push(HealRoundTrace {
                round: round_pass2,
                outcome: fail_outcome,
                error_count: 1,
                warning_count: 0,
                usage: pass2_resp.usage,
            });
        }
    }

    build_pass1_fallback_outcome(ctx, state, pass1, snapshot, true)
}

fn apply_pass2_patch(
    ctx: &HealRunCtx<'_>,
    candidate: &ArchitectureDocument,
    pass1_patch: &TopologyPatch,
    raw_content: &str,
) -> Result<(ArchitectureDocument, TopologyPatch, NormalizationReport), HealRoundOutcome> {
    let mut audit_patch =
        extract_and_parse_wire_patch(raw_content).map_err(|_| HealRoundOutcome::WireParseFailed)?;
    canonicalize_patch_catalog_refs(&mut audit_patch, ctx.registry);
    let p2_ctx = HygieneContext {
        mode: HygieneMode::VisionPass2,
        peer_supports_edge_description: ctx.config.peer_supports_edge_description,
        source_evidence: None,
    };
    let (audit_patch, p2_norm) =
        normalize_ai_topology_patch(candidate, ctx.page_id, &audit_patch, ctx.registry, &p2_ctx)
            .map_err(|_| HealRoundOutcome::ValidationFailed)?;

    match apply_topology_patch(candidate, &audit_patch) {
        Ok(PatchApplyOutcome::Applied { document, .. }) => {
            let mut combined = pass1_patch.clone();
            combined.operations.extend(audit_patch.operations);
            if !audit_patch.summary.trim().is_empty() {
                combined.summary =
                    format!("{} (edge audit: {})", combined.summary, audit_patch.summary);
            }
            Ok((*document, combined, p2_norm))
        }
        Ok(PatchApplyOutcome::Conflict { .. }) => {
            let pass1_node_count = candidate
                .pages
                .iter()
                .find(|p| p.id == ctx.page_id)
                .map_or(0, |p| p.topology.nodes.len());
            match apply_topology_patch(ctx.base_doc, &audit_patch) {
                Ok(PatchApplyOutcome::Applied { document, .. })
                    if document
                        .pages
                        .iter()
                        .find(|p| p.id == ctx.page_id)
                        .is_some_and(|p| p.topology.nodes.len() >= pass1_node_count) =>
                {
                    Ok((*document, audit_patch, p2_norm))
                }
                _ => Err(HealRoundOutcome::EditGateConflict),
            }
        }
        Err(_) => Err(HealRoundOutcome::ValidationFailed),
    }
}

fn build_pass1_fallback_outcome(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    mut pass1: Pass1Candidate,
    snapshot: &VisionHeuristicsSnapshot,
    pass2_attempted: bool,
) -> SemanticHealOutcome {
    pass1
        .val_report
        .issues
        .extend(snapshot.collect_issues(Severity::Warning));
    let rounds_used = if pass2_attempted {
        pass1.round + 1
    } else {
        pass1.round
    };
    SemanticHealOutcome {
        status: SemanticHealStatus::ReadyForApproval,
        provider_id: pass1.provider_id,
        model_id: state.last_model_id.clone(),
        request_id: ctx.request_id.to_string(),
        rounds_used,
        cumulative_tokens: state.cumulative_tokens,
        traces: std::mem::take(&mut state.traces),
        proposed_document: Some(pass1.candidate),
        pass1_document: None,
        applied_patch: Some(pass1.patch),
        conflicts: Vec::new(),
        validation: pass1.val_report,
        normalization_report: Some(pass1.norm_report),
        last_raw_response_redacted: state.last_raw_redacted.take(),
        prompt_redactions: state.prompt_redactions,
    }
}

fn page_element_counts(doc: &ArchitectureDocument, page_id: &str) -> (usize, usize, usize) {
    doc.pages
        .iter()
        .find(|p| p.id == page_id)
        .map_or((0, 0, 0), |p| {
            (
                p.topology.nodes.len(),
                p.topology.containers.len(),
                p.topology.edges.len(),
            )
        })
}

fn count_validation_severities(report: &ValidationReport) -> (usize, usize) {
    let errors = report
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .count();
    let warnings = report
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Warning)
        .count();
    (errors, warnings)
}

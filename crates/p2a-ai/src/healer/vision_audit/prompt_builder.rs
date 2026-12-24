use p2a_ports::{AiCompletionResponse, PortErrorCategory};
use p2a_schema::{ArchitectureDocument, Severity, ValidationIssue};

use crate::error::AiError;
use crate::healer::vision_heuristics::{
    collect_vision_audit_issues, find_disconnected_component_groups, find_isolated_vision_nodes,
    find_suspicious_aws_edge_anomalies, DisconnectedComponentGroup, AI_VISION_EDGE_AUDIT_CODE,
};
use crate::healer::HealRunCtx;
use crate::progress::{complete_structured_with_progress, AiProgressStage};
use crate::prompt::{build_completion_request, PromptBuildInput};

pub(super) struct VisionHeuristicsSnapshot {
    pub(super) disconnected: Vec<DisconnectedComponentGroup>,
    pub(super) isolated: Vec<(String, String, Option<String>)>,
    pub(super) edge_anomalies: Vec<ValidationIssue>,
}

impl VisionHeuristicsSnapshot {
    pub(super) fn analyze(doc: &ArchitectureDocument, page_id: &str) -> Self {
        Self {
            disconnected: find_disconnected_component_groups(doc, page_id),
            isolated: find_isolated_vision_nodes(doc, page_id),
            edge_anomalies: find_suspicious_aws_edge_anomalies(doc, page_id),
        }
    }

    pub(super) fn collect_issues(&self, severity: Severity) -> Vec<ValidationIssue> {
        collect_vision_audit_issues(
            &self.disconnected,
            &self.isolated,
            &self.edge_anomalies,
            severity,
        )
    }

    pub(super) fn total_issue_count(&self) -> usize {
        self.disconnected.len() + self.isolated.len() + self.edge_anomalies.len()
    }

    pub(super) fn progress_message(&self) -> String {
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

pub(super) async fn call_pass2_provider(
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
        max_context_bytes: ctx.effective_max_context_bytes,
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

//! Surgical Round 2 quality refinement helpers: anchors refinement onto `r1_doc`,
//! enforces non-regression on nodes/edges/trust boundaries, and merges patches cleanly.

use std::collections::HashSet;

use p2a_schema::{ArchitectureDocument, Severity, ValidationReport};
use p2a_validator::validator_codes;

use crate::healer::{HealLoopState, HealRunCtx, Pass1Candidate};

use super::diagnostics::HIGH_SIGNAL_WARNING_CODES;

pub(super) fn working_document<'a>(
    ctx: &'a HealRunCtx<'_>,
    state: &'a HealLoopState,
) -> &'a ArchitectureDocument {
    state
        .ready_snapshot
        .as_ref()
        .and_then(|snap| snap.outcome.proposed_document.as_ref())
        .unwrap_or(ctx.base_doc)
}

fn count_warning_code(report: &ValidationReport, code: &str) -> usize {
    report
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Warning && i.code == code)
        .count()
}

pub(super) fn apply_quality_refinement_guard_and_merge(
    ctx: &HealRunCtx<'_>,
    state: &HealLoopState,
    mut pass2: Pass1Candidate,
) -> Result<(Pass1Candidate, Option<ArchitectureDocument>), String> {
    let Some(snap) = state.ready_snapshot.as_ref() else {
        return Ok((pass2, None));
    };
    let Some(r1_doc) = snap.outcome.proposed_document.as_ref() else {
        return Ok((pass2, None));
    };

    let r1_page = r1_doc
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .ok_or_else(|| format!("Round 1 snapshot missing page '{}'", ctx.page_id))?;
    let r2_page = pass2
        .candidate
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .ok_or_else(|| format!("Round 2 refinement lost page '{}'", ctx.page_id))?;

    let r2_node_ids: HashSet<&str> = r2_page
        .topology
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    let dropped_nodes: Vec<&str> = r1_page
        .topology
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| !r2_node_ids.contains(id))
        .collect();
    if !dropped_nodes.is_empty() || r2_page.topology.nodes.len() < r1_page.topology.nodes.len() {
        return Err(format!(
            "Round 2 quality refinement dropped valid Round 1 node(s) [{}]; keeping Round 1 topology",
            dropped_nodes.join(", ")
        ));
    }

    let r1_iam_target = count_warning_code(
        &snap.outcome.validation,
        validator_codes::BP_IAM_DIRECT_TO_TARGET_SERVICE,
    );
    let r2_iam_target = count_warning_code(
        &pass2.val_report,
        validator_codes::BP_IAM_DIRECT_TO_TARGET_SERVICE,
    );
    let allowed_edge_drops = r1_iam_target.saturating_sub(r2_iam_target);
    let min_allowed_edges = r1_page
        .topology
        .edges
        .len()
        .saturating_sub(allowed_edge_drops);
    if r2_page.topology.edges.len() < min_allowed_edges {
        return Err(format!(
            "Round 2 quality refinement dropped edges ({} < {}, allowed IAM-target drops: {}); keeping Round 1 topology",
            r2_page.topology.edges.len(),
            r1_page.topology.edges.len(),
            allowed_edge_drops
        ));
    }

    for &code in HIGH_SIGNAL_WARNING_CODES {
        let r1_count = count_warning_code(&snap.outcome.validation, code);
        let r2_count = count_warning_code(&pass2.val_report, code);
        if r2_count > r1_count {
            return Err(format!(
                "Round 2 quality refinement worsened '{code}' boundary/edge warnings ({r2_count} > {r1_count}); keeping Round 1 topology"
            ));
        }
    }

    if let Some(r1_patch) = snap.outcome.applied_patch.as_ref() {
        let mut combined = r1_patch.clone();
        combined.operations.extend(pass2.patch.operations);
        if !pass2.patch.summary.trim().is_empty() {
            combined.summary = format!(
                "{} (quality refinement: {})",
                combined.summary, pass2.patch.summary
            );
        }
        pass2.patch = combined;
    }

    if let Some(r1_norm) = snap.outcome.normalization_report.as_ref() {
        let mut merged_norm = r1_norm.clone();
        merged_norm.merge_from(pass2.norm_report);
        pass2.norm_report = merged_norm;
    }

    Ok((pass2, Some(r1_doc.clone())))
}

//! Conservative, idempotent, permutation-invariant AI topology hygiene normalizer (`DQA-2` / `ADR-014`).
//!
//! Operates strictly on AI-owned `TopologyPatch` candidates after catalog canonicalization and
//! prior to `apply_topology_patch`. Never invents VPCs, NAT gateways, accounts, or region names,
//! never mutates actors/edge-directions/numbering, and never runs on manual UI/MCP patches or imports.

mod adopt;
mod edge_labels;
mod evidence;
mod helpers;
mod types;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitectureDocument, TopologyPatch};
use p2a_security_core::Redactor;

pub use evidence::extract_source_boundary_evidence;
pub use types::{
    HygieneChange, HygieneContext, HygieneDiagnostic, HygieneError, HygieneMode, HygieneRule,
    NormalizationReport, SourceBoundaryEvidence, HYGIENE_RULE_VERSION, MAX_EDGE_LABEL_SCALARS,
    MAX_HYGIENE_APPLIED, MAX_HYGIENE_DIAGNOSTICS, MAX_HYGIENE_TEXT_SCALARS,
};

/// Conservatively normalizes an AI-owned [`TopologyPatch`] against `base_doc` (`page_id`)
/// and `catalog`, returning the normalized patch and a bounded, redacted [`NormalizationReport`].
pub fn normalize_ai_topology_patch(
    base_doc: &ArchitectureDocument,
    page_id: &str,
    patch: &TopologyPatch,
    catalog: &CatalogRegistry,
    ctx: &HygieneContext,
) -> Result<(TopologyPatch, NormalizationReport), HygieneError> {
    let base_page = base_doc
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .ok_or_else(|| HygieneError::PageNotFound {
            page_id: page_id.to_string(),
        })?;

    if patch.target_page_id != page_id {
        return Err(HygieneError::TargetPageMismatch {
            expected: page_id.to_string(),
            actual: patch.target_page_id.clone(),
        });
    }

    if ctx.mode.is_noop() {
        return Ok((patch.clone(), NormalizationReport::new(ctx.mode)));
    }

    let redactor = Redactor::new();
    let mut normalized = patch.clone();
    let mut report = NormalizationReport::new(ctx.mode);

    adopt::apply_boundary_rules(
        base_page,
        &mut normalized,
        catalog,
        ctx,
        &redactor,
        &mut report,
    );
    edge_labels::apply_short_edge_label_rule(
        base_doc,
        base_page,
        &mut normalized,
        ctx,
        &redactor,
        &mut report,
    );
    edge_labels::apply_diagnostic_only_rules(base_page, &normalized, &redactor, &mut report);

    Ok((normalized, report))
}

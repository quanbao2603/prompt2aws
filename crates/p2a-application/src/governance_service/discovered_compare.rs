//! Read-only discovered AWS/MiniStack document comparison for Drift (`p2a-application`).

use p2a_drift::{
    compare_diagram_with_source, normalize_document_to_source_graph,
    propose_source_to_diagram_patch, ArchitectureSourceKind, DiagramToIacProposal,
    SourceOfTruthPolicy,
};
use p2a_iac::IacImportPreview;
use p2a_schema::patch::PatchActor;
use p2a_schema::ArchitectureDocument;

use super::SourceComparisonBundle;
use crate::ApplicationError;

/// Request bundle for comparing a diagram against a read-only discovered AWS/MiniStack document.
#[derive(Debug, Clone)]
pub struct CompareDiagramDiscoveredRequest<'a> {
    pub diagram_doc: &'a ArchitectureDocument,
    pub discovered_doc: &'a ArchitectureDocument,
    pub source_kind: ArchitectureSourceKind,
    pub source_id: &'a str,
    pub policy: SourceOfTruthPolicy,
    pub observed_at: &'a str,
    pub actor: PatchActor,
}

/// Compares a canonical diagram against a read-only discovered AWS/MiniStack document.
///
/// Read-only invariant: `diagram_to_iac_proposal` is stubbed out (`requires_approval = false`,
/// zero operations) so live cloud discovery NEVER enables cloud writeback.
pub(crate) fn compare_diagram_against_discovered_doc_impl(
    req: CompareDiagramDiscoveredRequest<'_>,
) -> Result<SourceComparisonBundle, ApplicationError> {
    let src_graph = normalize_document_to_source_graph(
        req.discovered_doc,
        req.source_kind,
        req.source_id,
        req.observed_at,
    )?;
    let drift = compare_diagram_with_source(req.diagram_doc, &src_graph, req.policy)?;
    let source_to_diagram_proposal =
        propose_source_to_diagram_patch(req.diagram_doc, req.discovered_doc, &drift, req.actor)?;
    let mapped_count: usize = req
        .discovered_doc
        .pages
        .iter()
        .map(|p| {
            p.topology
                .nodes
                .iter()
                .filter(|n| n.catalog_ref.is_some())
                .count()
        })
        .sum();
    let import_preview = IacImportPreview {
        source_kind: req.source_kind.as_str().to_string(),
        source_id: req.source_id.to_string(),
        document: req.discovered_doc.clone(),
        mapped_count,
        unknown_resources: Vec::new(),
        warnings: Vec::new(),
        validation: None,
        requires_approval: true,
    };
    let diagram_to_iac_proposal = DiagramToIacProposal {
        proposal_id: format!("cloud_ro_{}", drift.report_id),
        document_id: req.diagram_doc.meta.id.clone(),
        document_revision: req.diagram_doc.document_revision,
        base_topology_fingerprint: drift.diagram_topology_fingerprint.clone(),
        target_topology_fingerprint: drift.source_fingerprint.clone(),
        presentation_only_skipped: true,
        operations: Vec::new(),
        proposed_hcl_preview:
            "# Read-only live cloud discovery; Diagram -> Cloud writes are disabled.\n".to_string(),
        validation: None,
        requires_approval: false,
    };
    Ok(SourceComparisonBundle {
        import_preview,
        drift,
        source_to_diagram_proposal,
        diagram_to_iac_proposal,
    })
}

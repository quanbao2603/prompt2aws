use crate::canonical::{fingerprint_full, fingerprint_topology};
use crate::error::{error_codes, SchemaError};
use crate::model::{ArchitectureDocument, ArchitecturePage};
use crate::patch::topology_ops::{
    apply_add_annotation, apply_add_container, apply_add_edge, apply_add_node,
    apply_delete_annotation, apply_delete_container, apply_delete_edge, apply_delete_node,
    apply_move_node_parent, apply_update_annotation, apply_update_container, apply_update_edge,
    apply_update_node,
};
use crate::patch::types::{
    ConflictKind, PatchApplyOutcome, PatchConflict, TopologyOperation, TopologyPatch,
    CURRENT_PATCH_VERSION,
};
use crate::validation::validate_document;

/// Atomically applies a `TopologyPatch` to a document.
///
/// Guarantees:
/// - Edit Gate checks `base_topology_fingerprint` (and `base_full_fingerprint` if supplied).
/// - User `layout_overrides` are preserved verbatim when only layout changed since the prompt began.
/// - Deleting containers/nodes with dependent children or edges requires `cascade: true`, otherwise returns `RequiresApproval`.
/// - All-or-nothing: any invalid operation or post-patch validation error leaves the original document untouched.
pub fn apply_topology_patch(
    doc: &ArchitectureDocument,
    patch: &TopologyPatch,
) -> Result<PatchApplyOutcome, SchemaError> {
    validate_topology_patch_header(patch)?;

    let current_topo_fp = fingerprint_topology(doc)?;
    if let Some(conflict) = check_topology_fingerprints(doc, patch, &current_topo_fp)? {
        return Ok(PatchApplyOutcome::Conflict { conflict });
    }

    let mut candidate = doc.clone();
    let page = candidate
        .pages
        .iter_mut()
        .find(|p| p.id == patch.target_page_id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_TARGET_PAGE_NOT_FOUND,
            message: format!("target page '{}' not found", patch.target_page_id),
        })?;

    for op in &patch.operations {
        if let Some(conflict) = apply_topology_operation(page, op, &current_topo_fp)? {
            return Ok(PatchApplyOutcome::Conflict { conflict });
        }
    }

    let report = validate_document(&candidate);
    if report.has_errors() {
        return Err(SchemaError::ValidationFailed { report });
    }

    candidate.document_revision = candidate.document_revision.saturating_add(1);
    let topo_fp = fingerprint_topology(&candidate)?;
    let full_fp = fingerprint_full(&candidate)?;

    Ok(PatchApplyOutcome::Applied {
        document: Box::new(candidate),
        validation: report,
        topology_fingerprint: topo_fp,
        full_fingerprint: full_fp,
    })
}

fn validate_topology_patch_header(patch: &TopologyPatch) -> Result<(), SchemaError> {
    if patch.patch_kind != "topology" {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!(
                "expected patch_kind 'topology', found '{}'",
                patch.patch_kind
            ),
        });
    }
    if patch.patch_version != CURRENT_PATCH_VERSION {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("unsupported patch_version {}", patch.patch_version),
        });
    }
    Ok(())
}

fn check_topology_fingerprints(
    doc: &ArchitectureDocument,
    patch: &TopologyPatch,
    current_topo_fp: &str,
) -> Result<Option<PatchConflict>, SchemaError> {
    if current_topo_fp != patch.base_topology_fingerprint {
        return Ok(Some(PatchConflict {
            kind: ConflictKind::TopologyStale,
            code: error_codes::PATCH_CONFLICT_TOPOLOGY.to_string(),
            message: "document topology changed since base_topology_fingerprint; rebase, merge, or cancel".to_string(),
            expected_fingerprint: Some(patch.base_topology_fingerprint.clone()),
            current_fingerprint: Some(current_topo_fp.to_string()),
            affected_ids: Vec::new(),
        }));
    }

    if let Some(expected_full) = &patch.base_full_fingerprint {
        let current_full_fp = fingerprint_full(doc)?;
        if &current_full_fp != expected_full {
            return Ok(Some(PatchConflict {
                kind: ConflictKind::FullDocumentStale,
                code: error_codes::PATCH_CONFLICT_FULL.to_string(),
                message: "document changed since base_full_fingerprint".to_string(),
                expected_fingerprint: Some(expected_full.clone()),
                current_fingerprint: Some(current_full_fp),
                affected_ids: Vec::new(),
            }));
        }
    }

    Ok(None)
}

fn apply_topology_operation(
    page: &mut ArchitecturePage,
    op: &TopologyOperation,
    current_topo_fp: &str,
) -> Result<Option<PatchConflict>, SchemaError> {
    match op {
        TopologyOperation::AddContainer { container } => {
            apply_add_container(page, container)?;
            Ok(None)
        }
        TopologyOperation::UpdateContainer { id, changes } => {
            apply_update_container(page, id, changes)?;
            Ok(None)
        }
        TopologyOperation::DeleteContainer { id, cascade } => {
            apply_delete_container(page, id, *cascade, current_topo_fp)
        }
        TopologyOperation::AddNode { node } => {
            apply_add_node(page, node)?;
            Ok(None)
        }
        TopologyOperation::UpdateNode { id, changes } => {
            apply_update_node(page, id, changes)?;
            Ok(None)
        }
        TopologyOperation::DeleteNode { id, cascade } => {
            apply_delete_node(page, id, *cascade, current_topo_fp)
        }
        TopologyOperation::MoveNodeParent { id, parent } => {
            apply_move_node_parent(page, id, parent)?;
            Ok(None)
        }
        TopologyOperation::AddEdge { edge } => {
            apply_add_edge(page, edge)?;
            Ok(None)
        }
        TopologyOperation::UpdateEdge { id, changes } => {
            apply_update_edge(page, id, changes)?;
            Ok(None)
        }
        TopologyOperation::DeleteEdge { id } => {
            apply_delete_edge(page, id)?;
            Ok(None)
        }
        TopologyOperation::AddAnnotation { annotation } => {
            apply_add_annotation(page, annotation)?;
            Ok(None)
        }
        TopologyOperation::UpdateAnnotation { id, changes } => {
            apply_update_annotation(page, id, changes)?;
            Ok(None)
        }
        TopologyOperation::DeleteAnnotation { id } => {
            apply_delete_annotation(page, id)?;
            Ok(None)
        }
    }
}

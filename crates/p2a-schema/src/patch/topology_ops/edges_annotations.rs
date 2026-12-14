use crate::error::{error_codes, SchemaError};
use crate::model::{Annotation, ArchitecturePage, Edge};
use crate::patch::types::{AnnotationChanges, EdgeChanges};

pub(crate) fn apply_add_edge(page: &mut ArchitecturePage, edge: &Edge) -> Result<(), SchemaError> {
    if page.topology.edges.iter().any(|e| e.id == edge.id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::DUPLICATE_ID,
            message: format!("edge '{}' already exists", edge.id),
        });
    }
    page.topology.edges.push(edge.clone());
    Ok(())
}

pub(crate) fn apply_update_edge(
    page: &mut ArchitecturePage,
    id: &str,
    changes: &EdgeChanges,
) -> Result<(), SchemaError> {
    let mut endpoints_changed = false;
    let target = page
        .topology
        .edges
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("edge '{id}' not found"),
        })?;
    if let Some(v) = &changes.from {
        if *v != target.from {
            endpoints_changed = true;
        }
        target.from = v.clone();
    }
    if let Some(v) = &changes.to {
        if *v != target.to {
            endpoints_changed = true;
        }
        target.to = v.clone();
    }
    if let Some(v) = &changes.label {
        target.label = v.clone();
    }
    if let Some(v) = &changes.description {
        target.description = v.clone();
    }
    if let Some(v) = changes.direction {
        target.direction = v;
    }
    if let Some(v) = &changes.relation {
        target.relation = *v;
    }
    if let Some(v) = &changes.style {
        target.style = v.clone();
    }
    if let Some(v) = &changes.iac_dependency {
        target.iac_dependency = *v;
    }
    if let Some(v) = &changes.simulation_action {
        target.simulation_action = v.clone();
    }
    if endpoints_changed {
        page.layout_overrides.edges.remove(id);
    }
    Ok(())
}

pub(crate) fn apply_delete_edge(page: &mut ArchitecturePage, id: &str) -> Result<(), SchemaError> {
    let before = page.topology.edges.len();
    page.topology.edges.retain(|e| e.id != id);
    if page.topology.edges.len() == before {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("edge '{id}' not found"),
        });
    }
    Ok(())
}

pub(crate) fn apply_add_annotation(
    page: &mut ArchitecturePage,
    annotation: &Annotation,
) -> Result<(), SchemaError> {
    if page
        .topology
        .annotations
        .iter()
        .any(|a| a.id == annotation.id)
    {
        return Err(SchemaError::PatchRejected {
            code: error_codes::DUPLICATE_ID,
            message: format!("annotation '{}' already exists", annotation.id),
        });
    }
    page.topology.annotations.push(annotation.clone());
    Ok(())
}

pub(crate) fn apply_update_annotation(
    page: &mut ArchitecturePage,
    id: &str,
    changes: &AnnotationChanges,
) -> Result<(), SchemaError> {
    let target = page
        .topology
        .annotations
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("annotation '{id}' not found"),
        })?;
    if let Some(v) = changes.kind {
        target.kind = v;
    }
    if let Some(v) = &changes.text {
        target.text = v.clone();
    }
    if let Some(v) = &changes.attach_to {
        target.attach_to = v.clone();
    }
    if let Some(v) = &changes.parent {
        target.parent = v.clone();
    }
    Ok(())
}

pub(crate) fn apply_delete_annotation(
    page: &mut ArchitecturePage,
    id: &str,
) -> Result<(), SchemaError> {
    let before = page.topology.annotations.len();
    page.topology.annotations.retain(|a| a.id != id);
    if page.topology.annotations.len() == before {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("annotation '{id}' not found"),
        });
    }
    page.layout_overrides.annotations.remove(id);
    Ok(())
}

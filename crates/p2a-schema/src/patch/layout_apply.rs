use crate::canonical::{fingerprint_full, fingerprint_topology};
use crate::error::{error_codes, SchemaError};
use crate::layout::{EdgeRoutingStyle, LabelPosition, Layer, Point2D, PortAnchor};
use crate::model::{ArchitectureDocument, ArchitecturePage};
use crate::patch::types::{
    ConflictKind, LayoutOperation, LayoutPatch, PatchApplyOutcome, PatchConflict, Size2D,
    CURRENT_PATCH_VERSION,
};
use crate::validation::validate_document;

/// Atomically applies a `LayoutPatch` to a document.
/// Never modifies semantic `topology` and requires `base_full_fingerprint` to match.
pub fn apply_layout_patch(
    doc: &ArchitectureDocument,
    patch: &LayoutPatch,
) -> Result<PatchApplyOutcome, SchemaError> {
    validate_layout_patch_header(patch)?;

    let current_full_fp = fingerprint_full(doc)?;
    if current_full_fp != patch.base_full_fingerprint {
        return Ok(PatchApplyOutcome::Conflict {
            conflict: PatchConflict {
                kind: ConflictKind::FullDocumentStale,
                code: error_codes::PATCH_CONFLICT_FULL.to_string(),
                message: "document changed since base_full_fingerprint; layout patch cannot apply to stale geometry".to_string(),
                expected_fingerprint: Some(patch.base_full_fingerprint.clone()),
                current_fingerprint: Some(current_full_fp),
                affected_ids: Vec::new(),
            },
        });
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
        apply_layout_operation(page, op)?;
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

fn validate_layout_patch_header(patch: &LayoutPatch) -> Result<(), SchemaError> {
    if patch.patch_kind != "layout" {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("expected patch_kind 'layout', found '{}'", patch.patch_kind),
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

fn apply_layout_operation(
    page: &mut ArchitecturePage,
    op: &LayoutOperation,
) -> Result<(), SchemaError> {
    match op {
        LayoutOperation::PinContainer {
            id,
            position,
            size,
            locked,
            collapsed,
            layer_id,
        } => apply_pin_container(page, id, *position, *size, *locked, *collapsed, layer_id),
        LayoutOperation::UnpinContainer { id } => {
            apply_unpin_container(page, id);
            Ok(())
        }
        LayoutOperation::PinNode {
            id,
            position,
            size,
            label_position,
            layer_id,
        } => apply_pin_node(page, id, *position, *size, *label_position, layer_id),
        LayoutOperation::UnpinNode { id } => {
            apply_unpin_node(page, id);
            Ok(())
        }
        LayoutOperation::SetEdgeRoute {
            id,
            source_port,
            target_port,
            waypoints,
            label_offset,
            color,
            routing_style,
            clear_routing_style,
        } => apply_set_edge_route(
            page,
            &EdgeRouteUpdate {
                id,
                source_port: *source_port,
                target_port: *target_port,
                waypoints,
                label_offset: *label_offset,
                color,
                routing_style: *routing_style,
                clear_routing_style: *clear_routing_style,
            },
        ),
        LayoutOperation::PinAnnotation {
            id,
            position,
            size,
            layer_id,
        } => apply_pin_annotation(page, id, *position, *size, layer_id),
        LayoutOperation::SetTheme { theme } => {
            page.layout_overrides.theme = Some(theme.clone());
            Ok(())
        }
        LayoutOperation::UpsertLayer { layer } => {
            apply_upsert_layer(page, layer);
            Ok(())
        }
        LayoutOperation::DeleteLayer { id } => {
            page.layout_overrides.layers.retain(|l| l.id != *id);
            Ok(())
        }
    }
}

fn apply_pin_container(
    page: &mut ArchitecturePage,
    id: &str,
    position: Point2D,
    size: Option<Size2D>,
    locked: Option<bool>,
    collapsed: Option<bool>,
    layer_id: &Option<String>,
) -> Result<(), SchemaError> {
    if !page.topology.containers.iter().any(|c| c.id == id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("container '{id}' does not exist in topology"),
        });
    }
    let entry = page
        .layout_overrides
        .containers
        .entry(id.to_string())
        .or_default();
    entry.x = Some(position.x);
    entry.y = Some(position.y);
    if let Some(sz) = size {
        entry.w = Some(sz.w);
        entry.h = Some(sz.h);
    }
    entry.pinned = true;
    if let Some(l) = locked {
        entry.locked = l;
    }
    if let Some(c) = collapsed {
        entry.collapsed = c;
    }
    if let Some(layer) = layer_id {
        entry.layer_id = Some(layer.clone());
    }
    Ok(())
}

fn apply_unpin_container(page: &mut ArchitecturePage, id: &str) {
    let should_remove = if let Some(entry) = page.layout_overrides.containers.get_mut(id) {
        entry.pinned = false;
        entry.x = None;
        entry.y = None;
        !entry.locked
            && !entry.collapsed
            && entry.w.is_none()
            && entry.h.is_none()
            && entry.direction.is_none()
            && entry.layer_id.is_none()
    } else {
        false
    };
    if should_remove {
        page.layout_overrides.containers.remove(id);
    }
}

fn apply_pin_node(
    page: &mut ArchitecturePage,
    id: &str,
    position: Point2D,
    size: Option<Size2D>,
    label_position: Option<LabelPosition>,
    layer_id: &Option<String>,
) -> Result<(), SchemaError> {
    if !page.topology.nodes.iter().any(|n| n.id == id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("node '{id}' does not exist in topology"),
        });
    }
    let entry = page
        .layout_overrides
        .nodes
        .entry(id.to_string())
        .or_default();
    entry.x = Some(position.x);
    entry.y = Some(position.y);
    if let Some(sz) = size {
        entry.w = Some(sz.w);
        entry.h = Some(sz.h);
    }
    entry.pinned = true;
    if let Some(lp) = label_position {
        entry.label_position = Some(lp);
    }
    if let Some(layer) = layer_id {
        entry.layer_id = Some(layer.clone());
    }
    Ok(())
}

fn apply_unpin_node(page: &mut ArchitecturePage, id: &str) {
    let should_remove = if let Some(entry) = page.layout_overrides.nodes.get_mut(id) {
        entry.pinned = false;
        entry.x = None;
        entry.y = None;
        entry.w.is_none()
            && entry.h.is_none()
            && entry.label_position.is_none()
            && entry.layer_id.is_none()
    } else {
        false
    };
    if should_remove {
        page.layout_overrides.nodes.remove(id);
    }
}

struct EdgeRouteUpdate<'a> {
    id: &'a str,
    source_port: Option<PortAnchor>,
    target_port: Option<PortAnchor>,
    waypoints: &'a [Point2D],
    label_offset: Option<Point2D>,
    color: &'a Option<String>,
    routing_style: Option<EdgeRoutingStyle>,
    clear_routing_style: bool,
}

fn apply_set_edge_route(
    page: &mut ArchitecturePage,
    upd: &EdgeRouteUpdate<'_>,
) -> Result<(), SchemaError> {
    let EdgeRouteUpdate {
        id,
        source_port,
        target_port,
        waypoints,
        label_offset,
        color,
        routing_style,
        clear_routing_style,
    } = *upd;
    if !page.topology.edges.iter().any(|e| e.id == id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("edge '{id}' does not exist in topology"),
        });
    }
    let is_empty = {
        let entry = page
            .layout_overrides
            .edges
            .entry(id.to_string())
            .or_default();
        entry.source_port = source_port;
        entry.target_port = target_port;
        entry.waypoints = waypoints.to_vec();
        entry.label_offset = label_offset;
        entry.color = color.clone();
        if clear_routing_style {
            entry.routing_style = None;
        } else if let Some(style) = routing_style {
            entry.routing_style = Some(style);
        }
        entry.is_empty()
    };
    if is_empty {
        page.layout_overrides.edges.remove(id);
    }
    Ok(())
}

fn apply_pin_annotation(
    page: &mut ArchitecturePage,
    id: &str,
    position: Point2D,
    size: Option<Size2D>,
    layer_id: &Option<String>,
) -> Result<(), SchemaError> {
    if !page.topology.annotations.iter().any(|a| a.id == id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("annotation '{id}' does not exist in topology"),
        });
    }
    let entry = page
        .layout_overrides
        .annotations
        .entry(id.to_string())
        .or_default();
    entry.x = Some(position.x);
    entry.y = Some(position.y);
    if let Some(sz) = size {
        entry.w = Some(sz.w);
        entry.h = Some(sz.h);
    }
    entry.pinned = true;
    if let Some(layer) = layer_id {
        entry.layer_id = Some(layer.clone());
    }
    Ok(())
}

fn apply_upsert_layer(page: &mut ArchitecturePage, layer: &Layer) {
    if let Some(existing) = page
        .layout_overrides
        .layers
        .iter_mut()
        .find(|l| l.id == layer.id)
    {
        *existing = layer.clone();
    } else {
        page.layout_overrides.layers.push(layer.clone());
    }
}

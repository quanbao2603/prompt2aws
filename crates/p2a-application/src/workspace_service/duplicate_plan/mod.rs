//! Source extraction, parent remapping, ID allocation, and layout-override offsetting
//! for `CanvasEditService::duplicate_elements_atomic` (`F-R17-05`).

mod duplicate;
mod remap;
pub(super) mod types;

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::{
    ContainerLayoutOverride, EdgeLayoutOverride, LayoutOverrides, NodeLayoutOverride, Point2D,
};
use p2a_schema::{ArchitectureDocument, Container, Edge, Node};

use self::remap::{
    allocate_copy_id, remap_parent, resolve_pin_rect, sort_containers_parents_first,
    validate_pin_rect, ParentRemapContext,
};
pub use self::types::{
    DuplicateElementsRequest, DuplicateElementsResult, DuplicatePinRect, DuplicateSnapshotPayload,
    DuplicatedElementRef, DuplicatedElementType,
};
use super::commands::element_types::collect_page_ids;
use crate::ApplicationError;

pub(super) struct ExtractedSource {
    pub containers: Vec<Container>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub pin_positions: BTreeMap<String, DuplicatePinRect>,
    pub source_overrides: Option<LayoutOverrides>,
    pub is_cross_page: bool,
}

pub(super) struct DuplicateApplyOutcome {
    pub duplicated_ids: Vec<DuplicatedElementRef>,
    pub duplicated_edge_ids: Vec<String>,
    pub id_map: BTreeMap<String, String>,
    pub fidelity_warnings: Vec<String>,
}

pub(super) fn extract_duplicate_source(
    doc: &ArchitectureDocument,
    target_page_idx: usize,
    target_page_id: &str,
    req: &DuplicateElementsRequest,
) -> Result<ExtractedSource, ApplicationError> {
    let source_page_opt = match req.source_page_id.as_deref() {
        Some(sid) => {
            let found = doc.pages.iter().find(|p| p.id == sid);
            if found.is_none() && req.snapshot.is_none() {
                return Err(ApplicationError::PageNotFound {
                    page_id: sid.to_string(),
                });
            }
            found
        }
        None if req.snapshot.is_none() => Some(&doc.pages[target_page_idx]),
        None => None,
    };

    if let Some(snap) = &req.snapshot {
        if snap.containers.is_empty() && snap.nodes.is_empty() {
            return Err(ApplicationError::InvalidInput {
                code: "APP_DUPLICATE_EMPTY",
                message: "clipboard snapshot contains no containers or nodes".to_string(),
            });
        }
        for (id, pin) in &snap.pin_positions {
            validate_pin_rect(id, pin)?;
        }
        let is_cross_page = req
            .source_page_id
            .as_deref()
            .is_none_or(|sid| sid != target_page_id);
        return Ok(ExtractedSource {
            containers: snap.containers.clone(),
            nodes: snap.nodes.clone(),
            edges: snap.edges.clone(),
            pin_positions: snap.pin_positions.clone(),
            source_overrides: source_page_opt.map(|p| p.layout_overrides.clone()),
            is_cross_page,
        });
    }

    let Some(src_page) = source_page_opt else {
        return Err(ApplicationError::InvalidInput {
            code: "APP_DUPLICATE_EMPTY",
            message: "either snapshot or selected element IDs must be provided".to_string(),
        });
    };

    let sel_containers: BTreeSet<&str> = req
        .selected_container_ids
        .iter()
        .map(String::as_str)
        .collect();
    let sel_nodes: BTreeSet<&str> = req.selected_node_ids.iter().map(String::as_str).collect();
    if sel_containers.is_empty() && sel_nodes.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "APP_DUPLICATE_EMPTY",
            message: "no containers or nodes selected to duplicate".to_string(),
        });
    }

    let containers: Vec<Container> = src_page
        .topology
        .containers
        .iter()
        .filter(|c| sel_containers.contains(c.id.as_str()))
        .cloned()
        .collect();
    let nodes: Vec<Node> = src_page
        .topology
        .nodes
        .iter()
        .filter(|n| sel_nodes.contains(n.id.as_str()))
        .cloned()
        .collect();
    if containers.is_empty() && nodes.is_empty() {
        return Err(ApplicationError::NotFound {
            code: "APP_DUPLICATE_SELECTION_NOT_FOUND",
            message: format!("selected elements were not found on page '{}'", src_page.id),
        });
    }

    let mut copied_ids: BTreeSet<&str> = BTreeSet::new();
    for c in &containers {
        copied_ids.insert(c.id.as_str());
    }
    for n in &nodes {
        copied_ids.insert(n.id.as_str());
    }
    let edges: Vec<Edge> = src_page
        .topology
        .edges
        .iter()
        .filter(|e| copied_ids.contains(e.from.as_str()) && copied_ids.contains(e.to.as_str()))
        .cloned()
        .collect();

    Ok(ExtractedSource {
        containers,
        nodes,
        edges,
        pin_positions: BTreeMap::new(),
        source_overrides: Some(src_page.layout_overrides.clone()),
        is_cross_page: src_page.id != target_page_id,
    })
}

pub(super) fn apply_duplicate_plan(
    next_doc: &mut ArchitectureDocument,
    target_page_idx: usize,
    target_page_id: &str,
    extracted: &ExtractedSource,
    dx: f64,
    dy: f64,
) -> DuplicateApplyOutcome {
    let target_page = &mut next_doc.pages[target_page_idx];
    let existing_container_ids: BTreeSet<String> = target_page
        .topology
        .containers
        .iter()
        .map(|c| c.id.clone())
        .collect();
    let mut used_ids = collect_page_ids(target_page);

    let sorted_containers = sort_containers_parents_first(&extracted.containers);
    let mut id_map = BTreeMap::new();
    for c in &sorted_containers {
        id_map.insert(c.id.clone(), allocate_copy_id(&c.id, &mut used_ids));
    }
    for n in &extracted.nodes {
        id_map.insert(n.id.clone(), allocate_copy_id(&n.id, &mut used_ids));
    }

    let mut duplicated_ids = Vec::new();
    let mut duplicated_edge_ids = Vec::new();
    let mut fidelity_warnings = Vec::new();
    let parent_ctx = ParentRemapContext {
        target_page_id,
        id_map: &id_map,
        existing_target_containers: &existing_container_ids,
    };

    for orig in &sorted_containers {
        let Some(new_id) = id_map.get(&orig.id).cloned() else {
            continue;
        };
        let mut cloned = orig.clone();
        cloned.id = new_id.clone();
        cloned.parent = remap_parent(
            orig.parent.as_deref(),
            "container",
            &orig.id,
            &new_id,
            &parent_ctx,
            &mut fidelity_warnings,
        );
        target_page.topology.containers.push(cloned);
        duplicated_ids.push(DuplicatedElementRef {
            element_type: DuplicatedElementType::Container,
            id: new_id.clone(),
        });

        let src_ovr = extracted
            .source_overrides
            .as_ref()
            .and_then(|o| o.containers.get(&orig.id));
        if let Some(pin) = resolve_pin_rect(
            extracted.pin_positions.get(&orig.id),
            src_ovr.and_then(|o| {
                (o.pinned && o.x.is_some() && o.y.is_some()).then(|| DuplicatePinRect {
                    x: o.x.unwrap_or(0.0),
                    y: o.y.unwrap_or(0.0),
                    w: o.w,
                    h: o.h,
                })
            }),
        ) {
            target_page.layout_overrides.containers.insert(
                new_id,
                ContainerLayoutOverride {
                    x: Some((pin.x + dx).round()),
                    y: Some((pin.y + dy).round()),
                    w: pin.w.map(f64::round),
                    h: pin.h.map(f64::round),
                    pinned: true,
                    locked: src_ovr.is_some_and(|o| o.locked),
                    collapsed: src_ovr.is_some_and(|o| o.collapsed),
                    direction: src_ovr.and_then(|o| o.direction),
                    layer_id: src_ovr.and_then(|o| o.layer_id.clone()),
                },
            );
        }
    }

    for orig in &extracted.nodes {
        let Some(new_id) = id_map.get(&orig.id).cloned() else {
            continue;
        };
        let mut cloned = orig.clone();
        cloned.id = new_id.clone();
        cloned.parent = remap_parent(
            orig.parent.as_deref(),
            "node",
            &orig.id,
            &new_id,
            &parent_ctx,
            &mut fidelity_warnings,
        );
        if let Some(ref mut sim) = cloned.simulation {
            for ep in &mut sim.endpoints {
                if let Some(ref tid) = ep.target_node_id {
                    if let Some(mapped) = id_map.get(tid) {
                        ep.target_node_id = Some(mapped.clone());
                    }
                }
            }
        }
        target_page.topology.nodes.push(cloned);
        duplicated_ids.push(DuplicatedElementRef {
            element_type: DuplicatedElementType::Node,
            id: new_id.clone(),
        });

        let src_ovr = extracted
            .source_overrides
            .as_ref()
            .and_then(|o| o.nodes.get(&orig.id));
        if let Some(pin) = resolve_pin_rect(
            extracted.pin_positions.get(&orig.id),
            src_ovr.and_then(|o| {
                (o.pinned && o.x.is_some() && o.y.is_some()).then(|| DuplicatePinRect {
                    x: o.x.unwrap_or(0.0),
                    y: o.y.unwrap_or(0.0),
                    w: o.w,
                    h: o.h,
                })
            }),
        ) {
            target_page.layout_overrides.nodes.insert(
                new_id,
                NodeLayoutOverride {
                    x: Some((pin.x + dx).round()),
                    y: Some((pin.y + dy).round()),
                    w: pin.w.map(f64::round),
                    h: pin.h.map(f64::round),
                    pinned: true,
                    label_position: src_ovr.and_then(|o| o.label_position),
                    layer_id: src_ovr.and_then(|o| o.layer_id.clone()),
                },
            );
        }
    }

    for orig_edge in &extracted.edges {
        let (Some(new_from), Some(new_to)) =
            (id_map.get(&orig_edge.from), id_map.get(&orig_edge.to))
        else {
            fidelity_warnings.push(format!(
                "skipped edge '{}' because one or both endpoints were not copied",
                orig_edge.id
            ));
            continue;
        };
        let new_edge_id = allocate_copy_id(&orig_edge.id, &mut used_ids);
        let mut cloned = orig_edge.clone();
        cloned.id = new_edge_id.clone();
        cloned.from = new_from.clone();
        cloned.to = new_to.clone();
        target_page.topology.edges.push(cloned);
        duplicated_edge_ids.push(new_edge_id.clone());

        if let Some(src_e_ovr) = extracted
            .source_overrides
            .as_ref()
            .and_then(|o| o.edges.get(&orig_edge.id))
        {
            let mut cloned_ovr: EdgeLayoutOverride = src_e_ovr.clone();
            cloned_ovr.waypoints = cloned_ovr
                .waypoints
                .into_iter()
                .map(|pt| Point2D {
                    x: (pt.x + dx).round(),
                    y: (pt.y + dy).round(),
                })
                .collect();
            target_page
                .layout_overrides
                .edges
                .insert(new_edge_id, cloned_ovr);
        }
    }

    DuplicateApplyOutcome {
        duplicated_ids,
        duplicated_edge_ids,
        id_map,
        fidelity_warnings,
    }
}

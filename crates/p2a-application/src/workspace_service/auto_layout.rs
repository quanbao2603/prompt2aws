//! Visual containment adoption helper for `auto_layout_atomic`.
//!
//! Inspects current Rust-rendered geometry and adopts visually contained containers and nodes into
//! their innermost AWS-scope-valid enclosing container (verified against `ArchitectureValidator`
//! so forbidden placements like S3 in a Private Subnet fall back up the enclosing chain cleanly).

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;
use p2a_layout::{IntRect, LayoutResult};
use p2a_schema::{ArchitectureDocument, Container};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

#[derive(Debug, Clone)]
struct ContainerBox {
    id: String,
    rect: IntRect,
    area: i64,
}

/// Adopts visually contained containers and nodes on `doc.pages[page_idx]` into their innermost
/// AWS-scope-valid enclosing container using exact integer geometry from `current_layout`.
/// Returns total number of containers + nodes whose parent changed.
pub(super) fn adopt_visual_containment_on_page(
    doc: &mut ArchitectureDocument,
    page_idx: usize,
    current_layout: &LayoutResult,
    catalog: &CatalogRegistry,
) -> usize {
    let Some(page) = doc.pages.get(page_idx) else {
        return 0;
    };
    if page.topology.containers.is_empty() {
        return 0;
    }

    let mut boxes: Vec<ContainerBox> = page
        .topology
        .containers
        .iter()
        .filter_map(|c| {
            let geom = current_layout.containers.get(&c.id)?;
            if geom.collapsed || geom.outer_rect.is_empty() {
                return None;
            }
            let area = i64::from(geom.outer_rect.w).saturating_mul(i64::from(geom.outer_rect.h));
            Some(ContainerBox {
                id: c.id.clone(),
                rect: geom.outer_rect,
                area,
            })
        })
        .collect();
    if boxes.is_empty() {
        return 0;
    }

    // Smallest area first (innermost container first); deterministic tie-break by ID.
    boxes.sort_by(|a, b| a.area.cmp(&b.area).then_with(|| a.id.cmp(&b.id)));

    let validator = ArchitectureValidator::new(catalog);
    let mut adopted = adopt_containers(doc, page_idx, &boxes, &validator);
    adopted = adopted.saturating_add(adopt_nodes(
        doc,
        page_idx,
        current_layout,
        &boxes,
        &validator,
    ));
    adopted
}

fn adopt_containers(
    doc: &mut ArchitectureDocument,
    page_idx: usize,
    boxes_asc: &[ContainerBox],
    validator: &ArchitectureValidator<'_>,
) -> usize {
    let mut adopted = 0usize;
    // Outermost to innermost so outer parents settle before inner children.
    for item in boxes_asc.iter().rev() {
        let Some(c_idx) = doc.pages[page_idx]
            .topology
            .containers
            .iter()
            .position(|c| c.id == item.id)
        else {
            continue;
        };
        let current_parent = doc.pages[page_idx].topology.containers[c_idx]
            .parent
            .clone();
        let (cx2, cy2) = rect_center_x2(item.rect);

        let mut candidates: Vec<Option<String>> = boxes_asc
            .iter()
            .filter(|p| {
                p.id != item.id
                    && p.area > item.area
                    && point_x2_in_rect(cx2, cy2, p.rect)
                    && !would_create_cycle(
                        &doc.pages[page_idx].topology.containers,
                        &item.id,
                        &p.id,
                    )
            })
            .map(|p| Some(p.id.clone()))
            .collect();
        candidates.push(None);

        if candidates.first() == Some(&current_parent) {
            continue;
        }
        for cand in candidates {
            if cand == current_parent {
                break;
            }
            doc.pages[page_idx].topology.containers[c_idx].parent = cand;
            if !validator
                .validate(doc, ValidatorOptions::default())
                .has_errors()
            {
                adopted = adopted.saturating_add(1);
                break;
            }
            doc.pages[page_idx].topology.containers[c_idx].parent = current_parent.clone();
        }
    }
    adopted
}

fn adopt_nodes(
    doc: &mut ArchitectureDocument,
    page_idx: usize,
    current_layout: &LayoutResult,
    boxes_asc: &[ContainerBox],
    validator: &ArchitectureValidator<'_>,
) -> usize {
    let node_count = doc.pages[page_idx].topology.nodes.len();
    let mut adopted = 0usize;

    for n_idx in 0..node_count {
        let (node_id, current_parent) = {
            let n = &doc.pages[page_idx].topology.nodes[n_idx];
            (n.id.clone(), n.parent.clone())
        };
        let Some(node_geom) = current_layout.nodes.get(&node_id) else {
            continue;
        };
        let (cx2, cy2) = rect_center_x2(node_geom.body_rect);

        let mut candidates: Vec<Option<String>> = boxes_asc
            .iter()
            .filter(|c| point_x2_in_rect(cx2, cy2, c.rect))
            .map(|c| Some(c.id.clone()))
            .collect();
        candidates.push(None);

        if candidates.first() == Some(&current_parent) {
            continue;
        }
        for cand in candidates {
            if cand == current_parent {
                break;
            }
            doc.pages[page_idx].topology.nodes[n_idx].parent = cand;
            if !validator
                .validate(doc, ValidatorOptions::default())
                .has_errors()
            {
                adopted = adopted.saturating_add(1);
                break;
            }
            doc.pages[page_idx].topology.nodes[n_idx].parent = current_parent.clone();
        }
    }
    adopted
}

fn rect_center_x2(r: IntRect) -> (i64, i64) {
    (
        i64::from(r.x)
            .saturating_mul(2)
            .saturating_add(i64::from(r.w)),
        i64::from(r.y)
            .saturating_mul(2)
            .saturating_add(i64::from(r.h)),
    )
}

fn point_x2_in_rect(cx2: i64, cy2: i64, r: IntRect) -> bool {
    let min_x = i64::from(r.x).saturating_mul(2);
    let max_x = i64::from(r.x)
        .saturating_add(i64::from(r.w))
        .saturating_mul(2);
    let min_y = i64::from(r.y).saturating_mul(2);
    let max_y = i64::from(r.y)
        .saturating_add(i64::from(r.h))
        .saturating_mul(2);
    cx2 >= min_x && cx2 <= max_x && cy2 >= min_y && cy2 <= max_y
}

fn would_create_cycle(containers: &[Container], child_id: &str, new_parent_id: &str) -> bool {
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut cur = Some(new_parent_id);
    while let Some(cid) = cur {
        if cid == child_id {
            return true;
        }
        if !visited.insert(cid) {
            break;
        }
        cur = containers
            .iter()
            .find(|c| c.id == cid)
            .and_then(|c| c.parent.as_deref());
    }
    false
}

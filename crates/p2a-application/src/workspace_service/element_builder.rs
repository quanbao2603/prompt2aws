//! Service/resource node construction and AWS-scope parent fallback for `add_element_atomic`.

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_schema::catalog::{CatalogIconEntry, AWS_CATALOG_ID};
use p2a_schema::layout::{NodeLayoutOverride, Point2D};
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Edge, EdgeDirection,
    Node, NodeKind, ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::atomic_canvas::{AddElementRequest, QuickConnectFrom};
use super::container_builder::{collect_page_ids, next_indexed_id, sanitize_id_base};
use crate::ApplicationError;

pub(super) struct AddedElementOutcome {
    pub added_id: String,
    pub added_edge_id: Option<String>,
    pub summary_text: String,
    pub validation: ValidationReport,
}

pub(super) fn validate_pin_position(pin: Option<Point2D>) -> Result<(), ApplicationError> {
    if let Some(pos) = pin {
        if !pos.x.is_finite() || !pos.y.is_finite() {
            return Err(ApplicationError::InvalidInput {
                code: "APP_INVALID_PIN_POSITION",
                message: "pin_position coordinates must be finite numbers".to_string(),
            });
        }
    }
    Ok(())
}

pub(super) fn add_node_element(
    doc: &mut ArchitectureDocument,
    page_idx: usize,
    req: &AddElementRequest,
    catalog: &CatalogRegistry,
) -> Result<AddedElementOutcome, ApplicationError> {
    let entry = resolve_node_catalog_entry(req, catalog)?;
    let existing_ids = collect_page_ids(&doc.pages[page_idx]);
    let source_parent =
        resolve_quick_connect_source_parent(&doc.pages[page_idx], req.quick_connect_from.as_ref())?;
    let label = resolve_node_label(req, entry)?;

    let base_slug = entry
        .map(|e| e.slug.as_str())
        .or(req.slug.as_deref())
        .unwrap_or(&label);
    let new_node_id = next_indexed_id(&sanitize_id_base(base_slug, "aws_node", 48), &existing_ids);
    let new_edge =
        build_quick_connect_edge(req.quick_connect_from.as_ref(), &new_node_id, &existing_ids);

    let preferred = req.preferred_parent_id.clone().or(source_parent);
    let candidates = build_parent_chain(&doc.pages[page_idx], preferred.as_deref());
    let base_node = build_catalog_node(&new_node_id, &label, req.subtitle.clone(), entry);
    let (chosen_parent, validation) = pick_valid_node_parent(
        doc,
        page_idx,
        &base_node,
        new_edge.as_ref(),
        &candidates,
        catalog,
    )?;

    let mut final_node = base_node;
    final_node.parent = chosen_parent;
    doc.pages[page_idx].topology.nodes.push(final_node);
    let added_edge_id = new_edge.as_ref().map(|e| e.id.clone());
    if let Some(edge) = new_edge {
        doc.pages[page_idx].topology.edges.push(edge);
    }
    if let Some(pos) = req.pin_position {
        doc.pages[page_idx].layout_overrides.nodes.insert(
            new_node_id.clone(),
            NodeLayoutOverride {
                x: Some(pos.x),
                y: Some(pos.y),
                pinned: true,
                ..NodeLayoutOverride::default()
            },
        );
    }

    let summary_text = match &req.quick_connect_from {
        Some(qc) => format!("Connect {} -> {} ({new_node_id})", qc.source_node_id, label),
        None => format!("Add {label} ({new_node_id})"),
    };
    Ok(AddedElementOutcome {
        added_id: new_node_id,
        added_edge_id,
        summary_text,
        validation,
    })
}

fn resolve_quick_connect_source_parent(
    page: &ArchitecturePage,
    qc: Option<&QuickConnectFrom>,
) -> Result<Option<String>, ApplicationError> {
    let Some(qc) = qc else {
        return Ok(None);
    };
    let src = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == qc.source_node_id)
        .ok_or_else(|| ApplicationError::NotFound {
            code: "APP_SOURCE_NODE_NOT_FOUND",
            message: format!(
                "quick-connect source node '{}' not found",
                qc.source_node_id
            ),
        })?;
    Ok(src.parent.clone())
}

fn resolve_node_label(
    req: &AddElementRequest,
    entry: Option<&CatalogIconEntry>,
) -> Result<String, ApplicationError> {
    let explicit = req
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    match (explicit, entry) {
        (Some(lbl), _) => Ok(lbl),
        (None, Some(e)) => Ok(e.name.clone()),
        (None, None) => Err(ApplicationError::InvalidInput {
            code: "APP_INVALID_ELEMENT_SPEC",
            message: "node requires catalog_entry_id, slug, or non-empty label".to_string(),
        }),
    }
}

fn build_quick_connect_edge(
    qc: Option<&QuickConnectFrom>,
    new_node_id: &str,
    existing_ids: &BTreeSet<String>,
) -> Option<Edge> {
    let qc = qc?;
    let mut all_ids = existing_ids.clone();
    all_ids.insert(new_node_id.to_string());
    let src_part = sanitize_id_base(&qc.source_node_id, "src", 22);
    let dst_part = sanitize_id_base(new_node_id, "dst", 22);
    let edge_id = next_indexed_id(&format!("edge_{src_part}_{dst_part}"), &all_ids);
    Some(Edge {
        id: edge_id,
        from: qc.source_node_id.clone(),
        to: new_node_id.to_string(),
        label: qc
            .edge_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        description: None,
        direction: EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
    })
}

fn resolve_node_catalog_entry<'a>(
    req: &AddElementRequest,
    catalog: &'a CatalogRegistry,
) -> Result<Option<&'a CatalogIconEntry>, ApplicationError> {
    let eid = req
        .catalog_entry_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let slug = req.slug.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if eid.is_none() && slug.is_none() {
        return Ok(None);
    }
    if let Some(id) = eid {
        if let Some(hit) = catalog.get(id) {
            return Ok(Some(hit));
        }
    }
    let resolved = catalog.resolve_smart(eid, slug, req.label.as_deref().unwrap_or(""));
    if resolved.is_none() {
        if let Some(id) = eid {
            return Err(ApplicationError::NotFound {
                code: "APP_CATALOG_ENTRY_NOT_FOUND",
                message: format!("catalog entry '{id}' was not found"),
            });
        }
    }
    Ok(resolved)
}

fn build_catalog_node(
    id: &str,
    label: &str,
    subtitle: Option<String>,
    entry: Option<&CatalogIconEntry>,
) -> Node {
    let (kind, catalog_ref) = match entry {
        Some(e) => {
            let node_kind = match e.kind {
                CatalogEntryKind::Resource => NodeKind::Resource,
                _ => NodeKind::Service,
            };
            let cref = CatalogRef {
                catalog_id: AWS_CATALOG_ID.to_string(),
                entry_id: e.id.clone(),
                kind: e.kind,
                category: e.category.clone(),
                slug: e.slug.clone(),
                asset: Some(e.asset.clone()),
                service_entry_id: e.service_entry_id.clone(),
                aliases: Vec::new(),
                catalog_content_hash: None,
            };
            (node_kind, Some(cref))
        }
        None => (NodeKind::Service, None),
    };
    Node {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle,
        parent: None,
        catalog_ref,
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }
}

fn pick_valid_node_parent(
    doc: &ArchitectureDocument,
    page_idx: usize,
    base_node: &Node,
    new_edge: Option<&Edge>,
    candidates: &[Option<String>],
    catalog: &CatalogRegistry,
) -> Result<(Option<String>, ValidationReport), ApplicationError> {
    let validator = ArchitectureValidator::new(catalog);
    let mut last_report = ValidationReport::default();

    for cand in candidates {
        let mut trial = doc.clone();
        let mut node = base_node.clone();
        node.parent = cand.clone();
        trial.pages[page_idx].topology.nodes.push(node);
        if let Some(edge) = new_edge {
            trial.pages[page_idx].topology.edges.push(edge.clone());
        }
        let report = validator.validate(&trial, ValidatorOptions::default());
        if !report.has_errors() {
            return Ok((cand.clone(), report));
        }
        last_report = report;
    }
    Err(ApplicationError::ValidationBlocked {
        report: last_report,
    })
}

fn build_parent_chain(page: &ArchitecturePage, preferred: Option<&str>) -> Vec<Option<String>> {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = preferred;
    while let Some(cid) = cur {
        if !visited.insert(cid) {
            break;
        }
        if let Some(container) = page.topology.containers.iter().find(|c| c.id == cid) {
            chain.push(Some(container.id.clone()));
            cur = container.parent.as_deref();
        } else {
            break;
        }
    }
    chain.push(None);
    chain
}

use std::collections::{HashMap, HashSet};

use crate::error::{error_codes, ValidationIssue, ValidationReport};
use crate::layout::{EdgeLayoutOverride, LayoutOverrides};
use crate::migration::limits::MAX_EDGE_DESCRIPTION_BYTES;
use crate::model::ArchitecturePage;
use crate::projection::DrawioCompression;
use crate::validation::rules::{
    check_finite_number, check_hygiene_map, check_optional_box, check_port, has_container_cycle,
    is_valid_stable_id,
};

#[derive(Default)]
struct PageEntityIndex<'a> {
    all_entity_ids: HashSet<&'a str>,
    container_ids: HashSet<&'a str>,
    container_parents: HashMap<&'a str, Option<&'a str>>,
    endpoint_ids: HashSet<&'a str>,
    node_ids: HashSet<&'a str>,
    edge_ids: HashSet<&'a str>,
    annotation_ids: HashSet<&'a str>,
}

pub(crate) fn validate_page(
    page: &ArchitecturePage,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let mut index = PageEntityIndex::default();

    validate_containers(page, page_path, &mut index, report);
    validate_container_parents(page, page_path, &index, report);
    validate_nodes(page, page_path, &mut index, report);
    validate_edges(page, page_path, &mut index, report);
    validate_annotations(page, page_path, &mut index, report);

    validate_layout_overrides(
        &page.layout_overrides,
        &format!("{page_path}.layout_overrides"),
        &index,
        report,
    );

    validate_drawio_projections(page, page_path, report);
}

fn validate_containers<'a>(
    page: &'a ArchitecturePage,
    page_path: &str,
    index: &mut PageEntityIndex<'a>,
    report: &mut ValidationReport,
) {
    for (idx, container) in page.topology.containers.iter().enumerate() {
        let path = format!("{page_path}.topology.containers[{idx}]");
        if !is_valid_stable_id(&container.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{path}.id"),
                format!("invalid stable container id '{}'", container.id),
            ));
        } else if !index.all_entity_ids.insert(container.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{path}.id"),
                format!("duplicate entity id '{}'", container.id),
            ));
        } else {
            index.container_ids.insert(container.id.as_str());
            index.endpoint_ids.insert(container.id.as_str());
            index
                .container_parents
                .insert(container.id.as_str(), container.parent.as_deref());
        }

        check_hygiene_map(&container.metadata, &format!("{path}.metadata"), report);
        if let Some(iac) = &container.iac {
            check_hygiene_map(&iac.custom_args, &format!("{path}.iac.custom_args"), report);
        }
    }
}

fn validate_container_parents(
    page: &ArchitecturePage,
    page_path: &str,
    index: &PageEntityIndex<'_>,
    report: &mut ValidationReport,
) {
    for (idx, container) in page.topology.containers.iter().enumerate() {
        let path = format!("{page_path}.topology.containers[{idx}].parent");
        if let Some(parent_id) = &container.parent {
            if !index.container_ids.contains(parent_id.as_str()) {
                report.push(ValidationIssue::error(
                    error_codes::MISSING_PARENT,
                    &path,
                    format!(
                        "container '{}' references missing parent container '{}'",
                        container.id, parent_id
                    ),
                ));
            } else if has_container_cycle(container.id.as_str(), &index.container_parents) {
                report.push(ValidationIssue::error(
                    error_codes::CONTAINER_CYCLE,
                    &path,
                    format!(
                        "container '{}' participates in a parent cycle",
                        container.id
                    ),
                ));
            }
        }
    }
}

fn validate_nodes<'a>(
    page: &'a ArchitecturePage,
    page_path: &str,
    index: &mut PageEntityIndex<'a>,
    report: &mut ValidationReport,
) {
    for (idx, node) in page.topology.nodes.iter().enumerate() {
        let path = format!("{page_path}.topology.nodes[{idx}]");
        if !is_valid_stable_id(&node.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{path}.id"),
                format!("invalid stable node id '{}'", node.id),
            ));
        } else if !index.all_entity_ids.insert(node.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{path}.id"),
                format!("duplicate entity id '{}'", node.id),
            ));
        } else {
            index.node_ids.insert(node.id.as_str());
            index.endpoint_ids.insert(node.id.as_str());
        }

        if let Some(parent_id) = &node.parent {
            if !index.container_ids.contains(parent_id.as_str()) {
                report.push(ValidationIssue::error(
                    error_codes::MISSING_PARENT,
                    format!("{path}.parent"),
                    format!(
                        "node '{}' references missing parent container '{}'",
                        node.id, parent_id
                    ),
                ));
            }
        }

        check_hygiene_map(&node.metadata, &format!("{path}.metadata"), report);
        check_hygiene_map(&node.custom_data, &format!("{path}.custom_data"), report);
        if let Some(iac) = &node.iac {
            check_hygiene_map(&iac.custom_args, &format!("{path}.iac.custom_args"), report);
        }
        validate_node_numeric_slots(node, &path, report);
    }
}

fn validate_node_numeric_slots(
    node: &crate::model::Node,
    path: &str,
    report: &mut ValidationReport,
) {
    if let Some(pricing) = &node.pricing {
        if let Some(q) = pricing.quantity {
            check_finite_number(q, &format!("{path}.pricing.quantity"), report);
        }
        check_hygiene_map(
            &pricing.usage_profile,
            &format!("{path}.pricing.usage_profile"),
            report,
        );
    }
    if let Some(sim) = &node.simulation {
        if let Some(v) = sim.latency_ms {
            check_finite_number(v, &format!("{path}.simulation.latency_ms"), report);
        }
        if let Some(v) = sim.failure_rate_pct {
            check_finite_number(v, &format!("{path}.simulation.failure_rate_pct"), report);
        }
        if let Some(v) = sim.cache_hit_rate_pct {
            check_finite_number(v, &format!("{path}.simulation.cache_hit_rate_pct"), report);
        }
        if let Some(v) = sim.requests_per_second {
            check_finite_number(v, &format!("{path}.simulation.requests_per_second"), report);
        }
    }
}

fn validate_edges<'a>(
    page: &'a ArchitecturePage,
    page_path: &str,
    index: &mut PageEntityIndex<'a>,
    report: &mut ValidationReport,
) {
    for (idx, edge) in page.topology.edges.iter().enumerate() {
        let path = format!("{page_path}.topology.edges[{idx}]");
        if !is_valid_stable_id(&edge.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{path}.id"),
                format!("invalid stable edge id '{}'", edge.id),
            ));
        } else if !index.all_entity_ids.insert(edge.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{path}.id"),
                format!("duplicate entity id '{}'", edge.id),
            ));
        } else {
            index.edge_ids.insert(edge.id.as_str());
        }

        if !index.endpoint_ids.contains(edge.from.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::MISSING_EDGE_ENDPOINT,
                format!("{path}.from"),
                format!(
                    "edge '{}' source '{}' does not reference an existing node or container",
                    edge.id, edge.from
                ),
            ));
        }
        if !index.endpoint_ids.contains(edge.to.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::MISSING_EDGE_ENDPOINT,
                format!("{path}.to"),
                format!(
                    "edge '{}' target '{}' does not reference an existing node or container",
                    edge.id, edge.to
                ),
            ));
        }

        if let Some(desc) = &edge.description {
            if desc.len() > MAX_EDGE_DESCRIPTION_BYTES {
                report.push(ValidationIssue::error(
                    error_codes::EDGE_DESCRIPTION_TOO_LARGE,
                    format!("{path}.description"),
                    format!(
                        "edge '{}' description ({} bytes) exceeds max limit {} bytes",
                        edge.id,
                        desc.len(),
                        MAX_EDGE_DESCRIPTION_BYTES
                    ),
                ));
            }
        }
    }
}

fn validate_annotations<'a>(
    page: &'a ArchitecturePage,
    page_path: &str,
    index: &mut PageEntityIndex<'a>,
    report: &mut ValidationReport,
) {
    for (idx, ann) in page.topology.annotations.iter().enumerate() {
        let path = format!("{page_path}.topology.annotations[{idx}]");
        if !is_valid_stable_id(&ann.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{path}.id"),
                format!("invalid stable annotation id '{}'", ann.id),
            ));
        } else if !index.all_entity_ids.insert(ann.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{path}.id"),
                format!("duplicate entity id '{}'", ann.id),
            ));
        } else {
            index.annotation_ids.insert(ann.id.as_str());
        }

        if let Some(parent_id) = &ann.parent {
            if !index.container_ids.contains(parent_id.as_str()) {
                report.push(ValidationIssue::error(
                    error_codes::MISSING_PARENT,
                    format!("{path}.parent"),
                    format!(
                        "annotation '{}' references missing parent container '{}'",
                        ann.id, parent_id
                    ),
                ));
            }
        }
        if let Some(target_id) = &ann.attach_to {
            if !index.endpoint_ids.contains(target_id.as_str())
                && !index.edge_ids.contains(target_id.as_str())
            {
                report.push(ValidationIssue::error(
                    error_codes::MISSING_ANNOTATION_TARGET,
                    format!("{path}.attach_to"),
                    format!(
                        "annotation '{}' attach_to '{}' does not exist",
                        ann.id, target_id
                    ),
                ));
            }
        }
    }
}

fn validate_layout_overrides(
    overrides: &LayoutOverrides,
    base_path: &str,
    index: &PageEntityIndex<'_>,
    report: &mut ValidationReport,
) {
    let mut layer_ids = HashSet::new();
    for (idx, layer) in overrides.layers.iter().enumerate() {
        let path = format!("{base_path}.layers[{idx}].id");
        if !is_valid_stable_id(&layer.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                path,
                format!("invalid stable layer id '{}'", layer.id),
            ));
        } else if !layer_ids.insert(layer.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                path,
                format!("duplicate layer id '{}'", layer.id),
            ));
        }
    }

    for (id, ov) in &overrides.containers {
        let path = format!("{base_path}.containers.{id}");
        if !index.container_ids.contains(id.as_str()) {
            report.push(ValidationIssue::warning(
                error_codes::LAYOUT_ORPHAN_OVERRIDE,
                &path,
                format!("layout override references non-existent container '{id}'"),
            ));
        }
        check_optional_box(ov.x, ov.y, ov.w, ov.h, &path, report);
    }

    for (id, ov) in &overrides.nodes {
        let path = format!("{base_path}.nodes.{id}");
        if !index.node_ids.contains(id.as_str()) {
            report.push(ValidationIssue::warning(
                error_codes::LAYOUT_ORPHAN_OVERRIDE,
                &path,
                format!("layout override references non-existent node '{id}'"),
            ));
        }
        check_optional_box(ov.x, ov.y, ov.w, ov.h, &path, report);
    }

    for (id, ov) in &overrides.annotations {
        let path = format!("{base_path}.annotations.{id}");
        if !index.annotation_ids.contains(id.as_str()) {
            report.push(ValidationIssue::warning(
                error_codes::LAYOUT_ORPHAN_OVERRIDE,
                &path,
                format!("layout override references non-existent annotation '{id}'"),
            ));
        }
        check_optional_box(ov.x, ov.y, ov.w, ov.h, &path, report);
    }

    for (id, ov) in &overrides.edges {
        let path = format!("{base_path}.edges.{id}");
        if !index.edge_ids.contains(id.as_str()) {
            report.push(ValidationIssue::warning(
                error_codes::LAYOUT_ORPHAN_OVERRIDE,
                &path,
                format!("layout override references non-existent edge '{id}'"),
            ));
        }
        validate_edge_override(ov, &path, report);
    }
}

fn validate_edge_override(ov: &EdgeLayoutOverride, path: &str, report: &mut ValidationReport) {
    if let Some(port) = &ov.source_port {
        check_port(port, &format!("{path}.source_port"), report);
    }
    if let Some(port) = &ov.target_port {
        check_port(port, &format!("{path}.target_port"), report);
    }
    for (idx, pt) in ov.waypoints.iter().enumerate() {
        check_finite_number(pt.x, &format!("{path}.waypoints[{idx}].x"), report);
        check_finite_number(pt.y, &format!("{path}.waypoints[{idx}].y"), report);
    }
    if let Some(offset) = &ov.label_offset {
        check_finite_number(offset.x, &format!("{path}.label_offset.x"), report);
        check_finite_number(offset.y, &format!("{path}.label_offset.y"), report);
    }
}

fn validate_drawio_projections(
    page: &ArchitecturePage,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let Some(drawio) = &page.projections.drawio else {
        return;
    };
    let proj_path = format!("{page_path}.projections.drawio");
    if !drawio.opaque_cells.is_empty() {
        report.push(ValidationIssue::warning(
            error_codes::OPAQUE_PROJECTION_PRESERVED,
            format!("{proj_path}.opaque_cells"),
            format!(
                "{} opaque draw.io cell(s) preserved; export fidelity may be opaque-preserved",
                drawio.opaque_cells.len()
            ),
        ));
    }
    for (idx, opaque_page) in drawio.opaque_pages.iter().enumerate() {
        if opaque_page.raw_payload.is_some() || drawio.compression == DrawioCompression::Unknown {
            report.push(ValidationIssue::warning(
                error_codes::OPAQUE_PAGE_UNPARSED,
                format!("{proj_path}.opaque_pages[{idx}]"),
                format!(
                    "draw.io page '{}' retains raw unparsed payload ({})",
                    opaque_page.page_id,
                    opaque_page
                        .reason
                        .as_deref()
                        .unwrap_or("compressed or unsupported format")
                ),
            ));
        }
    }
}

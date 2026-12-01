use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use crate::error::{error_codes, ValidationIssue, ValidationReport};
use crate::layout::{EdgeLayoutOverride, PortAnchor};
use crate::model::ArchitectureDocument;
use crate::projection::DrawioCompression;
use crate::CURRENT_SCHEMA_VERSION;

const FORBIDDEN_SECRET_KEYS: &[&str] = &[
    "api_key",
    "apikey",
    "secret_access_key",
    "aws_secret_access_key",
    "aws_access_key_id",
    "session_token",
    "aws_session_token",
    "access_token",
    "refresh_token",
    "password",
    "passwd",
    "private_key",
    "client_secret",
    "cookie",
    "session_cookie",
    "authorization",
    "bearer_token",
];

const FORBIDDEN_RUNTIME_METRIC_KEYS: &[&str] = &[
    "request_count",
    "error_count",
    "latencies",
    "queue_depth",
    "cache_hits",
    "cache_misses",
    "throttle_count",
    "active_concurrency",
    "cumulative_cost_usd",
];

/// Checks whether a string satisfies stable ID syntax: `^[a-zA-Z][a-zA-Z0-9_-]{0,63}$`.
pub fn is_valid_stable_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_alphabetic() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

/// Runs runtime schema and domain invariant validation on an `ArchitectureDocument`.
/// Does not silently mutate the document.
pub fn validate_document(doc: &ArchitectureDocument) -> ValidationReport {
    let mut report = ValidationReport::default();

    // 1. Schema version
    if doc.schema_version == 0 {
        report.push(ValidationIssue::error(
            error_codes::INVALID_SCHEMA_VERSION,
            "schema_version",
            "schema_version must be >= 1",
        ));
    } else if doc.schema_version > CURRENT_SCHEMA_VERSION {
        report.push(ValidationIssue::error(
            error_codes::UNSUPPORTED_FUTURE_VERSION,
            "schema_version",
            format!(
                "unsupported future schema_version {} (max supported: {})",
                doc.schema_version, CURRENT_SCHEMA_VERSION
            ),
        ));
    }

    // 2. Meta ID
    if !is_valid_stable_id(&doc.meta.id) {
        report.push(ValidationIssue::error(
            error_codes::INVALID_ID,
            "meta.id",
            format!("invalid stable id '{}'", doc.meta.id),
        ));
    }

    // 3. Extensions namespace & hygiene
    for (key, value) in &doc.extensions {
        let path = format!("extensions.{key}");
        if !key.starts_with("x-") || key.len() <= 2 {
            report.push(ValidationIssue::error(
                error_codes::INVALID_EXTENSION_NAMESPACE,
                &path,
                format!("extension key '{key}' must use 'x-<owner>' namespace"),
            ));
        }
        check_hygiene_key_and_value(key, value, &path, &mut report);
    }

    // 4. Profiles hygiene
    if let Some(iac) = &doc.profiles.iac {
        check_hygiene_map(&iac.variables, "profiles.iac.variables", &mut report);
    }

    // 5. Pages
    if doc.pages.is_empty() {
        report.push(ValidationIssue::error(
            error_codes::EMPTY_PAGES,
            "pages",
            "document must contain at least one page",
        ));
        return report;
    }

    let mut page_ids = HashSet::new();
    for (page_idx, page) in doc.pages.iter().enumerate() {
        let page_path = format!("pages[{page_idx}]");

        if !is_valid_stable_id(&page.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{page_path}.id"),
                format!("invalid stable page id '{}'", page.id),
            ));
        } else if !page_ids.insert(page.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{page_path}.id"),
                format!("duplicate page id '{}'", page.id),
            ));
        }

        validate_page(page, &page_path, &mut report);
    }

    report
}

fn validate_page(
    page: &crate::model::ArchitecturePage,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let mut all_entity_ids = HashSet::new();
    let mut container_ids = HashSet::new();
    let mut container_parents: HashMap<&str, Option<&str>> = HashMap::new();
    let mut endpoint_ids = HashSet::new();
    let mut node_ids = HashSet::new();
    let mut edge_ids = HashSet::new();
    let mut annotation_ids = HashSet::new();

    // Containers
    for (idx, container) in page.topology.containers.iter().enumerate() {
        let path = format!("{page_path}.topology.containers[{idx}]");
        if !is_valid_stable_id(&container.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{path}.id"),
                format!("invalid stable container id '{}'", container.id),
            ));
        } else if !all_entity_ids.insert(container.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{path}.id"),
                format!("duplicate entity id '{}'", container.id),
            ));
        } else {
            container_ids.insert(container.id.as_str());
            endpoint_ids.insert(container.id.as_str());
            container_parents.insert(container.id.as_str(), container.parent.as_deref());
        }

        check_hygiene_map(&container.metadata, &format!("{path}.metadata"), report);
        if let Some(iac) = &container.iac {
            check_hygiene_map(&iac.custom_args, &format!("{path}.iac.custom_args"), report);
        }
    }

    // Container parent references & cycles
    for (idx, container) in page.topology.containers.iter().enumerate() {
        let path = format!("{page_path}.topology.containers[{idx}].parent");
        if let Some(parent_id) = &container.parent {
            if !container_ids.contains(parent_id.as_str()) {
                report.push(ValidationIssue::error(
                    error_codes::MISSING_PARENT,
                    &path,
                    format!(
                        "container '{}' references missing parent container '{}'",
                        container.id, parent_id
                    ),
                ));
            } else if has_container_cycle(container.id.as_str(), &container_parents) {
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

    // Nodes
    for (idx, node) in page.topology.nodes.iter().enumerate() {
        let path = format!("{page_path}.topology.nodes[{idx}]");
        if !is_valid_stable_id(&node.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{path}.id"),
                format!("invalid stable node id '{}'", node.id),
            ));
        } else if !all_entity_ids.insert(node.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{path}.id"),
                format!("duplicate entity id '{}'", node.id),
            ));
        } else {
            node_ids.insert(node.id.as_str());
            endpoint_ids.insert(node.id.as_str());
        }

        if let Some(parent_id) = &node.parent {
            if !container_ids.contains(parent_id.as_str()) {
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

    // Edges (endpoints may reference either nodes or containers)
    for (idx, edge) in page.topology.edges.iter().enumerate() {
        let path = format!("{page_path}.topology.edges[{idx}]");
        if !is_valid_stable_id(&edge.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{path}.id"),
                format!("invalid stable edge id '{}'", edge.id),
            ));
        } else if !all_entity_ids.insert(edge.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{path}.id"),
                format!("duplicate entity id '{}'", edge.id),
            ));
        } else {
            edge_ids.insert(edge.id.as_str());
        }

        if !endpoint_ids.contains(edge.from.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::MISSING_EDGE_ENDPOINT,
                format!("{path}.from"),
                format!(
                    "edge '{}' source '{}' does not reference an existing node or container",
                    edge.id, edge.from
                ),
            ));
        }
        if !endpoint_ids.contains(edge.to.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::MISSING_EDGE_ENDPOINT,
                format!("{path}.to"),
                format!(
                    "edge '{}' target '{}' does not reference an existing node or container",
                    edge.id, edge.to
                ),
            ));
        }
    }

    // Annotations
    for (idx, ann) in page.topology.annotations.iter().enumerate() {
        let path = format!("{page_path}.topology.annotations[{idx}]");
        if !is_valid_stable_id(&ann.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{path}.id"),
                format!("invalid stable annotation id '{}'", ann.id),
            ));
        } else if !all_entity_ids.insert(ann.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{path}.id"),
                format!("duplicate entity id '{}'", ann.id),
            ));
        } else {
            annotation_ids.insert(ann.id.as_str());
        }

        if let Some(parent_id) = &ann.parent {
            if !container_ids.contains(parent_id.as_str()) {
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
            if !endpoint_ids.contains(target_id.as_str()) && !edge_ids.contains(target_id.as_str())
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

    // Layout overrides validation
    validate_layout_overrides(
        &page.layout_overrides,
        &format!("{page_path}.layout_overrides"),
        &container_ids,
        &node_ids,
        &edge_ids,
        &annotation_ids,
        report,
    );

    // Projections warnings
    if let Some(drawio) = &page.projections.drawio {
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
            if opaque_page.raw_payload.is_some() || drawio.compression == DrawioCompression::Unknown
            {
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
}

fn validate_layout_overrides(
    overrides: &crate::layout::LayoutOverrides,
    base_path: &str,
    container_ids: &HashSet<&str>,
    node_ids: &HashSet<&str>,
    edge_ids: &HashSet<&str>,
    annotation_ids: &HashSet<&str>,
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
        if !container_ids.contains(id.as_str()) {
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
        if !node_ids.contains(id.as_str()) {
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
        if !annotation_ids.contains(id.as_str()) {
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
        if !edge_ids.contains(id.as_str()) {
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

fn check_port(port: &PortAnchor, path: &str, report: &mut ValidationReport) {
    let offset_path = format!("{path}.offset");
    if !port.offset.is_finite() {
        report.push(ValidationIssue::error(
            error_codes::LAYOUT_NON_FINITE_NUMBER,
            offset_path,
            "port offset must be a finite number",
        ));
    } else if !(0.0..=1.0).contains(&port.offset) {
        report.push(ValidationIssue::error(
            error_codes::LAYOUT_PORT_OFFSET_OUT_OF_RANGE,
            offset_path,
            format!("port offset {} must be within [0.0, 1.0]", port.offset),
        ));
    }
}

fn check_optional_box(
    x: Option<f64>,
    y: Option<f64>,
    w: Option<f64>,
    h: Option<f64>,
    path: &str,
    report: &mut ValidationReport,
) {
    if let Some(v) = x {
        check_finite_number(v, &format!("{path}.x"), report);
    }
    if let Some(v) = y {
        check_finite_number(v, &format!("{path}.y"), report);
    }
    if let Some(v) = w {
        if !v.is_finite() {
            report.push(ValidationIssue::error(
                error_codes::LAYOUT_NON_FINITE_NUMBER,
                format!("{path}.w"),
                "width must be a finite number",
            ));
        } else if v <= 0.0 {
            report.push(ValidationIssue::error(
                error_codes::LAYOUT_INVALID_DIMENSIONS,
                format!("{path}.w"),
                format!("width {v} must be > 0"),
            ));
        }
    }
    if let Some(v) = h {
        if !v.is_finite() {
            report.push(ValidationIssue::error(
                error_codes::LAYOUT_NON_FINITE_NUMBER,
                format!("{path}.h"),
                "height must be a finite number",
            ));
        } else if v <= 0.0 {
            report.push(ValidationIssue::error(
                error_codes::LAYOUT_INVALID_DIMENSIONS,
                format!("{path}.h"),
                format!("height {v} must be > 0"),
            ));
        }
    }
}

fn check_finite_number(value: f64, path: &str, report: &mut ValidationReport) {
    if !value.is_finite() {
        report.push(ValidationIssue::error(
            error_codes::LAYOUT_NON_FINITE_NUMBER,
            path,
            "numeric value must be finite (NaN/Infinity is forbidden)",
        ));
    }
}

fn has_container_cycle<'a>(start: &'a str, parents: &HashMap<&'a str, Option<&'a str>>) -> bool {
    let mut visited = HashSet::new();
    let mut current = Some(start);
    while let Some(id) = current {
        if !visited.insert(id) {
            return true;
        }
        current = parents.get(id).copied().flatten();
    }
    false
}

fn check_hygiene_map(
    map: &BTreeMap<String, Value>,
    base_path: &str,
    report: &mut ValidationReport,
) {
    for (k, v) in map {
        let path = format!("{base_path}.{k}");
        check_hygiene_key_and_value(k, v, &path, report);
    }
}

fn check_hygiene_key_and_value(
    key: &str,
    value: &Value,
    path: &str,
    report: &mut ValidationReport,
) {
    let normalized = key.to_ascii_lowercase().replace('-', "_");
    if FORBIDDEN_SECRET_KEYS.contains(&normalized.as_str()) {
        report.push(ValidationIssue::error(
            error_codes::FORBIDDEN_SECRET_FIELD,
            path,
            format!("secret/credential field '{key}' must not be stored in architecture document"),
        ));
    } else if FORBIDDEN_RUNTIME_METRIC_KEYS.contains(&normalized.as_str()) {
        report.push(ValidationIssue::error(
            error_codes::FORBIDDEN_RUNTIME_METRIC_FIELD,
            path,
            format!("runtime metric field '{key}' belongs in SimulationRun artifact, not in canonical document"),
        ));
    }

    match value {
        Value::Object(obj) => {
            for (child_k, child_v) in obj {
                let child_path = format!("{path}.{child_k}");
                check_hygiene_key_and_value(child_k, child_v, &child_path, report);
            }
        }
        Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                if let Value::Object(obj) = item {
                    for (child_k, child_v) in obj {
                        let child_path = format!("{path}[{idx}].{child_k}");
                        check_hygiene_key_and_value(child_k, child_v, &child_path, report);
                    }
                }
            }
        }
        _ => {}
    }
}

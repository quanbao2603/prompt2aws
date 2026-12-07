use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::error::{error_codes, SchemaError, ValidationIssue, ValidationReport};
use crate::model::{ArchitectureDocument, ArchitecturePage};

/// Hard UTF-8 byte ceiling per `Edge.description` (`16 KiB`).
pub const MAX_EDGE_DESCRIPTION_BYTES: usize = 16 * 1024;
/// AI generation budget ceiling for `Edge.description` bytes per page (`256 KiB`).
pub const MAX_AI_PAGE_DESCRIPTION_BYTES: usize = 256 * 1024;
/// Hard UTF-8 byte ceiling for total `Edge.description` bytes across a document (`1 MiB`).
pub const MAX_DOCUMENT_DESCRIPTION_BYTES: usize = 1024 * 1024;

/// Resource ceilings enforced when parsing/validating untrusted architecture documents (Refactor R3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentLimits {
    pub max_bytes: usize,
    pub max_pages: usize,
    pub max_containers_per_page: usize,
    pub max_nodes_per_page: usize,
    pub max_edges_per_page: usize,
    pub max_nesting_depth: usize,
    pub max_extensions: usize,
    pub max_opaque_xml_bytes: usize,
}

impl Default for DocumentLimits {
    fn default() -> Self {
        Self {
            max_bytes: 4 * 1024 * 1024,
            max_pages: 32,
            max_containers_per_page: 500,
            max_nodes_per_page: 2_000,
            max_edges_per_page: 5_000,
            max_nesting_depth: 16,
            max_extensions: 64,
            max_opaque_xml_bytes: 2 * 1024 * 1024,
        }
    }
}

/// Verifies structural resource limits (`DocumentLimits`) against an `ArchitectureDocument`.
pub fn check_document_limits(
    doc: &ArchitectureDocument,
    limits: DocumentLimits,
) -> Result<(), SchemaError> {
    let mut report = ValidationReport::default();

    if doc.extensions.len() > limits.max_extensions {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            "extensions",
            format!(
                "extensions count {} exceeds limit {}",
                doc.extensions.len(),
                limits.max_extensions
            ),
        ));
    }

    if doc.pages.len() > limits.max_pages {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            "pages",
            format!(
                "pages count {} exceeds limit {}",
                doc.pages.len(),
                limits.max_pages
            ),
        ));
    }

    let mut total_edge_description_bytes: usize = 0;
    for (idx, page) in doc.pages.iter().enumerate() {
        let base = format!("pages[{idx}]");
        check_page_limits(page, &base, limits, &mut report);
        for edge in &page.topology.edges {
            if let Some(desc) = &edge.description {
                total_edge_description_bytes =
                    total_edge_description_bytes.saturating_add(desc.len());
            }
        }
    }

    if total_edge_description_bytes > MAX_DOCUMENT_DESCRIPTION_BYTES {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            "pages",
            format!(
                "total edge description bytes ({total_edge_description_bytes}) exceeds limit {MAX_DOCUMENT_DESCRIPTION_BYTES}"
            ),
        ));
    }

    if report.has_errors() {
        return Err(SchemaError::ValidationFailed { report });
    }
    Ok(())
}

pub(crate) fn enforce_input_size(
    byte_len: usize,
    limits: DocumentLimits,
) -> Result<(), SchemaError> {
    if byte_len > limits.max_bytes {
        let mut report = ValidationReport::default();
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            "$",
            format!(
                "document payload {} bytes exceeds max_bytes limit {}",
                byte_len, limits.max_bytes
            ),
        ));
        return Err(SchemaError::ValidationFailed { report });
    }
    Ok(())
}

fn check_page_limits(
    page: &ArchitecturePage,
    base: &str,
    limits: DocumentLimits,
    report: &mut ValidationReport,
) {
    if page.topology.containers.len() > limits.max_containers_per_page {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            format!("{base}.topology.containers"),
            format!(
                "containers count {} exceeds limit {}",
                page.topology.containers.len(),
                limits.max_containers_per_page
            ),
        ));
    }
    if page.topology.nodes.len() > limits.max_nodes_per_page {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            format!("{base}.topology.nodes"),
            format!(
                "nodes count {} exceeds limit {}",
                page.topology.nodes.len(),
                limits.max_nodes_per_page
            ),
        ));
    }
    if page.topology.edges.len() > limits.max_edges_per_page {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            format!("{base}.topology.edges"),
            format!(
                "edges count {} exceeds limit {}",
                page.topology.edges.len(),
                limits.max_edges_per_page
            ),
        ));
    }

    for (e_idx, edge) in page.topology.edges.iter().enumerate() {
        if let Some(desc) = &edge.description {
            if desc.len() > MAX_EDGE_DESCRIPTION_BYTES {
                report.push(ValidationIssue::error(
                    error_codes::EDGE_DESCRIPTION_TOO_LARGE,
                    format!("{base}.topology.edges[{e_idx}].description"),
                    format!(
                        "edge '{}' description ({} bytes) exceeds limit {MAX_EDGE_DESCRIPTION_BYTES} bytes",
                        edge.id,
                        desc.len()
                    ),
                ));
            }
        }
    }

    check_container_nesting_depth(page, base, limits.max_nesting_depth, report);
    check_drawio_opaque_limit(page, base, limits.max_opaque_xml_bytes, report);
}

fn check_container_nesting_depth(
    page: &ArchitecturePage,
    base: &str,
    max_nesting_depth: usize,
    report: &mut ValidationReport,
) {
    // Check container nesting depth without looping forever on cycles.
    let parent_map: HashMap<&str, Option<&str>> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c.parent.as_deref()))
        .collect();
    for c in &page.topology.containers {
        let mut depth = 1usize;
        let mut cur = c.parent.as_deref();
        let mut hops = 0usize;
        while let Some(pid) = cur {
            hops += 1;
            depth += 1;
            if depth > max_nesting_depth {
                report.push(ValidationIssue::error(
                    error_codes::NESTING_DEPTH_EXCEEDED,
                    format!("{base}.topology.containers.{}", c.id),
                    format!(
                        "container '{}' exceeds max nesting depth {}",
                        c.id, max_nesting_depth
                    ),
                ));
                break;
            }
            if hops > parent_map.len() {
                break;
            }
            cur = parent_map.get(pid).copied().flatten();
        }
    }
}

fn check_drawio_opaque_limit(
    page: &ArchitecturePage,
    base: &str,
    max_opaque_xml_bytes: usize,
    report: &mut ValidationReport,
) {
    let Some(drawio) = page.projections.drawio.as_ref() else {
        return;
    };
    let opaque_bytes: usize = drawio
        .opaque_cells
        .iter()
        .map(|c| c.raw_xml.len())
        .sum::<usize>()
        .saturating_add(
            drawio
                .opaque_pages
                .iter()
                .map(|p| p.raw_payload.as_ref().map_or(0, String::len))
                .sum::<usize>(),
        );
    if opaque_bytes > max_opaque_xml_bytes {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            format!("{base}.projections.drawio"),
            format!(
                "opaque Draw.io XML size {} bytes exceeds limit {}",
                opaque_bytes, max_opaque_xml_bytes
            ),
        ));
    }
}

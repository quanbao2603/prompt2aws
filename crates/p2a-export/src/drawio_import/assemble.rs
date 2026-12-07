//! Assembles parsed Draw.io cells into a canonical `ArchitectureDocument` preview.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::{
    ContainerLayoutOverride, EdgeLayoutOverride, LayoutOverrides, NodeLayoutOverride,
};
use p2a_schema::projection::{
    DrawioCompression, DrawioProjection, ExportFidelity, OpaqueCell, PageProjections,
    ProjectionWarning,
};
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, BorderStyle, Container, ContainerKind, DocumentMeta,
    Edge, EdgeDirection, EdgeSemanticStyle, FlowDirection, Node, Severity, Topology,
};
use sha2::{Digest, Sha256};

use crate::error::export_error_codes;
use crate::report::{ExportWarning, ImportOutput, ImportSummary};

use super::style_infer::{
    canonical_id, infer_catalog_ref, infer_container_kind, infer_node_kind, is_opaque_vertex_style,
};
use super::xml_parser::{attr, RawCell};
use super::DrawioImportOptions;

#[derive(Default)]
struct AssemblyState {
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    overrides: LayoutOverrides,
    opaque_cells: Vec<OpaqueCell>,
    projection_warnings: Vec<ProjectionWarning>,
    summary: ImportSummary,
    used_ids: BTreeSet<String>,
    raw_to_canonical: BTreeMap<String, String>,
    container_kind_by_raw: BTreeMap<String, ContainerKind>,
    abs_origin: BTreeMap<String, (f64, f64)>,
}

pub(super) fn assemble_import_output(
    raw: &str,
    bytes: &[u8],
    cells: &[RawCell],
    compression: DrawioCompression,
    options: &DrawioImportOptions,
) -> ImportOutput {
    let source_fp = format!("sha256:{}", hex::encode(Sha256::digest(bytes)));
    let mut state = AssemblyState::default();

    index_vertices(cells, &mut state);
    emit_vertices(cells, &mut state);
    emit_edges(cells, &mut state);

    state.summary.opaque_cells_preserved = state.opaque_cells.len();
    state.summary.opaque_pages_preserved = 0;

    let warnings = build_import_warnings(&state.opaque_cells, &state.projection_warnings);
    let fidelity = if !state.opaque_cells.is_empty() {
        ExportFidelity::OpaquePreserved
    } else if state.summary.cells_skipped > 0 {
        ExportFidelity::Lossy
    } else {
        ExportFidelity::Lossless
    };

    let summary = state.summary.clone();
    let document = build_import_document(raw, source_fp, compression, fidelity, options, state);

    ImportOutput {
        document,
        fidelity,
        summary,
        warnings,
        requires_approval: true,
    }
}

fn index_vertices(cells: &[RawCell], state: &mut AssemblyState) {
    let mut cell_by_id: BTreeMap<&str, &RawCell> = BTreeMap::new();
    for cell in cells {
        if !is_mappable_vertex(cell) {
            continue;
        }
        cell_by_id.insert(cell.id.as_str(), cell);
        if is_opaque_vertex_style(&cell.style) {
            continue;
        }
        if let Some(kind) = infer_container_kind(&cell.style, &cell.value) {
            state.container_kind_by_raw.insert(cell.id.clone(), kind);
        }
    }

    // Resolve absolute coordinates recursively with a depth guard (handles any XML ordering).
    for cell in cells {
        if !is_mappable_vertex(cell) {
            continue;
        }
        let abs = resolve_abs_origin(cell.id.as_str(), &cell_by_id, &mut state.abs_origin, 0);
        state.abs_origin.insert(cell.id.clone(), abs);
    }

    // Pre-allocate stable canonical IDs for every mapped vertex (containers + nodes).
    for cell in cells {
        if !is_mappable_vertex(cell) || is_opaque_vertex_style(&cell.style) {
            continue;
        }
        let cid = alloc_unique_id(&cell.id, &mut state.used_ids);
        state.raw_to_canonical.insert(cell.id.clone(), cid);
    }
}

fn emit_vertices(cells: &[RawCell], state: &mut AssemblyState) {
    for cell in cells {
        if !is_mappable_vertex(cell) {
            continue;
        }
        if is_opaque_vertex_style(&cell.style) {
            push_opaque_cell(
                state,
                cell,
                "unsupported custom Draw.io shape preserved verbatim as opaque cell",
            );
            continue;
        }

        let abs = state
            .abs_origin
            .get(&cell.id)
            .copied()
            .unwrap_or((cell.x, cell.y));
        let id = state
            .raw_to_canonical
            .get(&cell.id)
            .cloned()
            .unwrap_or_else(|| canonical_id(&cell.id));
        let parent = cell
            .parent
            .as_deref()
            .filter(|p| *p != "0" && *p != "1" && state.container_kind_by_raw.contains_key(*p))
            .and_then(|p| state.raw_to_canonical.get(p).cloned());
        let positive_w = (cell.w.is_finite() && cell.w > 0.0).then_some(cell.w);
        let positive_h = (cell.h.is_finite() && cell.h > 0.0).then_some(cell.h);
        let label = if cell.value.is_empty() {
            id.clone()
        } else {
            cell.value.clone()
        };

        if let Some(kind) = state.container_kind_by_raw.get(&cell.id).cloned() {
            state.containers.push(Container {
                id: id.clone(),
                kind,
                label,
                subtitle: None,
                parent,
                icon_ref: None,
                border_style: cell
                    .style
                    .contains("dashed=1")
                    .then_some(BorderStyle::Dashed),
                metadata: BTreeMap::new(),
                iac: None,
                aws_ref: None,
            });
            state.overrides.containers.insert(
                id,
                ContainerLayoutOverride {
                    x: Some(abs.0),
                    y: Some(abs.1),
                    w: positive_w,
                    h: positive_h,
                    pinned: true,
                    ..Default::default()
                },
            );
            state.summary.containers_mapped += 1;
        } else {
            state.nodes.push(Node {
                id: id.clone(),
                kind: infer_node_kind(&cell.style),
                label,
                subtitle: None,
                parent,
                catalog_ref: infer_catalog_ref(&cell.style),
                icon_ref: None,
                metadata: BTreeMap::new(),
                iac: None,
                pricing: None,
                simulation: None,
                aws_ref: None,
                custom_data: BTreeMap::new(),
            });
            state.overrides.nodes.insert(
                id,
                NodeLayoutOverride {
                    x: Some(abs.0),
                    y: Some(abs.1),
                    w: positive_w,
                    h: positive_h,
                    pinned: true,
                    ..Default::default()
                },
            );
            state.summary.nodes_mapped += 1;
        }
    }
}

fn emit_edges(cells: &[RawCell], state: &mut AssemblyState) {
    for cell in cells {
        if !cell.edge {
            continue;
        }
        let (Some(source), Some(target)) = (cell.source.as_ref(), cell.target.as_ref()) else {
            push_opaque_cell(
                state,
                cell,
                "edge without resolvable source/target preserved as opaque",
            );
            state.summary.cells_skipped += 1;
            continue;
        };
        let (Some(from_id), Some(to_id)) = (
            state.raw_to_canonical.get(source.as_str()).cloned(),
            state.raw_to_canonical.get(target.as_str()).cloned(),
        ) else {
            push_opaque_cell(
                state,
                cell,
                "edge references an unmapped cell; preserved as opaque",
            );
            state.summary.cells_skipped += 1;
            continue;
        };

        let edge_id = alloc_unique_id(&cell.id, &mut state.used_ids);
        let direction = if cell.style.contains("startArrow=classic") {
            EdgeDirection::Bidirectional
        } else if cell.style.contains("endArrow=none") {
            EdgeDirection::None
        } else {
            EdgeDirection::OneWay
        };
        state.edges.push(Edge {
            id: edge_id.clone(),
            from: from_id,
            to: to_id,
            label: (!cell.value.is_empty()).then(|| cell.value.clone()),
            description: cell
                .description
                .as_ref()
                .filter(|d| !d.trim().is_empty())
                .cloned(),
            direction,
            relation: None,
            style: cell.style.contains("dashed=1").then(|| EdgeSemanticStyle {
                dashed: true,
                ..Default::default()
            }),
            iac_dependency: None,
            simulation_action: None,
        });
        if !cell.waypoints.is_empty() {
            state.overrides.edges.insert(
                edge_id,
                EdgeLayoutOverride {
                    waypoints: cell.waypoints.clone(),
                    ..Default::default()
                },
            );
        }
        state.summary.edges_mapped += 1;
    }
}

fn push_opaque_cell(state: &mut AssemblyState, cell: &RawCell, message: &str) {
    state.opaque_cells.push(OpaqueCell {
        cell_id: cell.id.clone(),
        parent_cell_id: cell.parent.clone(),
        raw_xml: cell.raw_xml.clone(),
    });
    state.projection_warnings.push(ProjectionWarning {
        code: "OPAQUE_SHAPE_PRESERVED".to_string(),
        severity: Severity::Warning,
        cell_id: Some(cell.id.clone()),
        message: message.to_string(),
    });
}

fn build_import_warnings(
    opaque_cells: &[OpaqueCell],
    projection_warnings: &[ProjectionWarning],
) -> Vec<ExportWarning> {
    let mut warnings = Vec::new();
    if !opaque_cells.is_empty() {
        warnings.push(ExportWarning::warning(
            export_error_codes::UNSUPPORTED_CAPABILITY,
            None,
            format!(
                "{} Draw.io cell(s) could not be mapped and were preserved as opaque",
                opaque_cells.len()
            ),
        ));
        for w in projection_warnings {
            warnings.push(ExportWarning {
                code: w.code.clone(),
                severity: w.severity,
                element_id: w.cell_id.clone(),
                message: w.message.clone(),
            });
        }
    }
    warnings
}

fn build_import_document(
    raw: &str,
    source_fp: String,
    compression: DrawioCompression,
    fidelity: ExportFidelity,
    options: &DrawioImportOptions,
    state: AssemblyState,
) -> ArchitectureDocument {
    let page = ArchitecturePage {
        id: "page_main".to_string(),
        name: options.page_name.clone(),
        direction: FlowDirection::Lr,
        profiles: Vec::new(),
        topology: Topology {
            containers: state.containers,
            nodes: state.nodes,
            edges: state.edges,
            annotations: Vec::new(),
        },
        layout_overrides: state.overrides,
        projections: PageProjections {
            drawio: Some(DrawioProjection {
                format: "drawio-mxfile".to_string(),
                source_version: attr(raw, "version").map(str::to_string),
                projection_schema_version: 1,
                source_fingerprint: Some(source_fp),
                compression,
                fidelity: Some(fidelity),
                warnings: state.projection_warnings,
                opaque_cells: state.opaque_cells,
                opaque_pages: Vec::new(),
            }),
        },
    };

    ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: options.document_id.clone(),
            title: format!("Imported from Draw.io ({})", options.page_name),
            description: None,
            default_region: None,
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["imported".to_string(), "drawio".to_string()],
        },
        pages: vec![page],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

fn is_mappable_vertex(cell: &RawCell) -> bool {
    cell.vertex && cell.id != "0" && cell.id != "1" && !cell.id.is_empty()
}

fn alloc_unique_id(raw_id: &str, used: &mut BTreeSet<String>) -> String {
    let base = canonical_id(raw_id);
    if used.insert(base.clone()) {
        return base;
    }
    for suffix in 2usize..=10_000 {
        let candidate = format!("{base}_{suffix}");
        let truncated: String = candidate.chars().take(64).collect();
        if used.insert(truncated.clone()) {
            return truncated;
        }
    }
    format!("{base}_dup")
}

fn resolve_abs_origin(
    raw_id: &str,
    cell_by_id: &BTreeMap<&str, &RawCell>,
    memo: &mut BTreeMap<String, (f64, f64)>,
    depth: usize,
) -> (f64, f64) {
    if let Some(&cached) = memo.get(raw_id) {
        return cached;
    }
    if depth > 32 {
        return (0.0, 0.0);
    }
    let Some(cell) = cell_by_id.get(raw_id) else {
        return (0.0, 0.0);
    };
    let parent_abs = match cell.parent.as_deref() {
        Some(p) if p != "0" && p != "1" && p != raw_id => {
            resolve_abs_origin(p, cell_by_id, memo, depth + 1)
        }
        _ => (0.0, 0.0),
    };
    let abs = (parent_abs.0 + cell.x, parent_abs.1 + cell.y);
    memo.insert(raw_id.to_string(), abs);
    abs
}

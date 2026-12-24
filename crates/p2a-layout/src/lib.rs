//! Pure deterministic Rust compound auto-layout & orthogonal edge routing engine (`p2a-layout`).
//!
//! Architecture invariants:
//! - Depends ONLY on `p2a-schema` (zero UI, network, filesystem, catalog, AWS SDK, or clock deps).
//! - All geometry is pure `i32` integer math; `f64` exists strictly inside `overrides.rs` (L4).
//! - Deterministic across all targets (no `HashMap` iteration).
//! - Never mutates `ArchitectureDocument` or silently deletes/moves user-pinned `layout_overrides`.

pub mod codes;
pub mod error;
pub mod geometry;
pub mod hierarchy;
mod labels;
mod layered;
pub mod limits;
pub mod metrics;
pub mod pipeline;
mod ports;
pub mod result;
mod router;
mod scene;
mod text;

#[cfg(feature = "debug-svg")]
pub use pipeline::debug_svg;
pub use pipeline::quality;
pub use scene::overrides;

use std::collections::BTreeMap;

use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, validate_document,
    ArchitectureDocument, ValidationIssue,
};

pub use error::LayoutError;
pub use geometry::{IntPoint, IntRect, IntSize, Segment};
pub use limits::LayoutLimits;
pub use metrics::{container_has_header_icon, LayoutMetrics};
#[cfg(feature = "debug-svg")]
pub use pipeline::debug_svg::render_debug_svg;
#[cfg(feature = "json-schema")]
pub use result::layout_result_json_schema;
pub use result::{
    AnnotationGeometry, AssignedPort, ContainerGeometry, EdgeRoute, HardQualityMetrics,
    LayoutOptions, LayoutQualityMetrics, LayoutResult, LayoutStats, NodeGeometry, RouteOrigin,
    SoftQualityMetrics, StabilityMode, LAYOUT_ENGINE_VERSION,
};
pub use text::{
    edge_label_chip_outer_size, grapheme_clusters, wrap_edge_label_bounded, wrap_text,
    ApproxTextMeasurer, TextMeasurer, WrappedEdgeLabel, WrappedText, EDGE_LABEL_ASCENT,
    EDGE_LABEL_CHIP_STROKE_CLEARANCE, EDGE_LABEL_FONT_SIZE, EDGE_LABEL_LINE_HEIGHT,
    EDGE_LABEL_MAX_CONTENT_WIDTH, EDGE_LABEL_MAX_LINES, EDGE_LABEL_PAD_X, EDGE_LABEL_PAD_Y,
};

use crate::hierarchy::Hierarchy;
use crate::labels::{place_annotations, place_edge_labels, EdgeLabelRequest};
use crate::limits::CancelGuard;
use crate::pipeline::nudging::nudge_collinear_edges;
use crate::pipeline::pack::{compute_hierarchical_placement, PlacedGeometry};
use crate::pipeline::pins::apply_pins_and_resolve_conflicts;
use crate::pipeline::quality::{compute_quality_metrics, QualityAuditInput};
use crate::ports::{assign_and_spread_ports, ResolvedEdgePorts};
use crate::router::{refine_orthogonal_routes, route_all_edges, RouteRequest};
use crate::scene::overrides::parse_overrides;
use crate::scene::{build_scene, Scene};

struct SharedDocMeta {
    canonical: ArchitectureDocument,
    topology_fp: String,
    full_fp: String,
    options_hash: String,
}

/// Computes deterministic compound layout and orthogonal edge routes for a single page.
///
/// Precondition: `doc` must pass structural schema validation (`p2a_schema::validate_document`).
/// Never mutates `doc` and never performs I/O.
pub fn layout_page(
    doc: &ArchitectureDocument,
    page_id: &str,
    options: &LayoutOptions,
    measurer: &dyn TextMeasurer,
    should_cancel: &dyn Fn() -> bool,
) -> Result<LayoutResult, LayoutError> {
    options.validate()?;
    let cancel = CancelGuard::new(should_cancel);
    cancel.check()?;

    let meta = prepare_canonical_doc(doc, options)?;
    let page_idx = meta
        .canonical
        .pages
        .iter()
        .position(|p| p.id == page_id)
        .ok_or_else(|| LayoutError::PageNotFound {
            page_id: page_id.to_string(),
        })?;
    layout_canonical_page(&meta, page_idx, options, measurer, &cancel)
}

fn layout_canonical_page(
    meta: &SharedDocMeta,
    page_idx: usize,
    options: &LayoutOptions,
    measurer: &dyn TextMeasurer,
    cancel: &CancelGuard<'_>,
) -> Result<LayoutResult, LayoutError> {
    cancel.check()?;
    let page = &meta.canonical.pages[page_idx];
    let mut diagnostics: Vec<ValidationIssue> = Vec::new();

    // P1: Parse & quantize layout overrides (sole f64 boundary) and build Scene.
    let parsed_overrides = parse_overrides(
        &page.topology,
        &page.layout_overrides,
        &options.limits,
        &mut diagnostics,
    );
    let metrics = options
        .metrics_override
        .clone()
        .unwrap_or_else(|| LayoutMetrics::for_display_mode(parsed_overrides.node_display));

    // P1-P2: Build Scene, handle collapse/hidden_ids, measure 2-rect footprints.
    let scene = build_scene(
        page,
        &parsed_overrides,
        metrics,
        options.grid,
        &options.limits,
        measurer,
        &mut diagnostics,
    )?;
    cancel.check()?;

    // P3: Hierarchy tree, LCA, and edge lifting.
    let hierarchy = Hierarchy::build(&scene);
    cancel.check()?;

    // P4-P5: Per-scope layered layout, shelf packing, bottom-up sizing, top-down placement.
    let mut placed = compute_hierarchical_placement(
        &scene,
        &hierarchy,
        &options.limits,
        cancel,
        &mut diagnostics,
    )?;

    // P6: Apply user pins (node > container > auto), expand containers, resolve sibling overlaps.
    let pin_push_iterations = apply_pins_and_resolve_conflicts(
        &scene,
        &hierarchy,
        &mut placed.containers,
        &mut placed.nodes,
        &options.limits,
        cancel,
        &mut diagnostics,
    )?;

    route_and_finalize(
        meta,
        page_idx,
        scene,
        &hierarchy,
        placed,
        FinalizeInput {
            edge_routing: parsed_overrides.edge_routing,
            pin_push_iterations,
            options,
            cancel,
        },
        diagnostics,
    )
}

fn prepare_canonical_doc(
    doc: &ArchitectureDocument,
    options: &LayoutOptions,
) -> Result<SharedDocMeta, LayoutError> {
    // P0: Structural precondition + deterministic canonicalization (L2, L5).
    let pre_report = validate_document(doc);
    if pre_report.has_errors() {
        return Err(LayoutError::InvalidTopology { report: pre_report });
    }
    let canonical = canonicalize_document(doc);
    let topology_fp =
        fingerprint_topology(&canonical).map_err(|_| LayoutError::InternalInvariant {
            detail: "failed to compute canonical topology fingerprint",
        })?;
    let full_fp = fingerprint_full(&canonical).map_err(|_| LayoutError::InternalInvariant {
        detail: "failed to compute canonical full fingerprint",
    })?;
    let options_hash = options.canonical_hash()?;

    Ok(SharedDocMeta {
        canonical,
        topology_fp,
        full_fp,
        options_hash,
    })
}

struct FinalizeInput<'a> {
    edge_routing: p2a_schema::layout::EdgeRoutingStyle,
    pin_push_iterations: usize,
    options: &'a LayoutOptions,
    cancel: &'a CancelGuard<'a>,
}

fn route_and_finalize(
    meta: &SharedDocMeta,
    page_idx: usize,
    scene: Scene,
    hierarchy: &Hierarchy,
    mut placed: PlacedGeometry,
    input: FinalizeInput<'_>,
    mut diagnostics: Vec<ValidationIssue>,
) -> Result<LayoutResult, LayoutError> {
    // P6.9: Finalize annotation geometry BEFORE port selection & routing so wires avoid annotations.
    let annotations = place_annotations(
        &scene,
        &placed.containers,
        &placed.nodes,
        &input.options.limits,
        &mut diagnostics,
    )?;

    // P7: Assign and spread ports across nodes (body/label) and container borders.
    let resolved_ports = assign_and_spread_ports(
        &scene,
        hierarchy,
        &mut placed.containers,
        &mut placed.nodes,
        &annotations,
        &mut diagnostics,
    );

    // P8.1: Orthogonal adaptive-grid A* routing (including shared-budget candidate refinement).
    let route_req = RouteRequest {
        scene: &scene,
        hierarchy,
        containers: &placed.containers,
        nodes: &placed.nodes,
        annotations: &annotations,
        ports: &resolved_ports,
        edge_routing_style: input.edge_routing,
        limits: &input.options.limits,
        cancel: input.cancel,
    };
    let mut routing = route_all_edges(&route_req, &mut diagnostics)?;

    // P8.2: Collinear segment nudging into parallel tracks.
    let nudged_segments = nudge_collinear_edges(
        &mut routing.edges,
        &placed.nodes,
        &annotations,
        scene.metrics.track_spacing,
        &mut diagnostics,
    );

    // P8.3: Refine cramped boundary stubs and center Z-bends cleanly in open corridors.
    refine_orthogonal_routes(&route_req, &mut routing.edges, input.cancel)?;
    sync_updated_ports(
        &routing.updated_ports,
        &mut placed.containers,
        &mut placed.nodes,
    );

    // P9.1: Bounded lexicographic edge-label placement after routing and nudging.
    let label_summary = place_edge_labels(
        &EdgeLabelRequest {
            scene: &scene,
            containers: &placed.containers,
            nodes: &placed.nodes,
            annotations: &annotations,
            limits: &input.options.limits,
            cancel: input.cancel,
        },
        &mut routing.edges,
        &mut diagnostics,
    )?;

    // Compute overall bounding box (no automatic origin shift per D2).
    let bounds = compute_page_bounds(
        &placed.containers,
        &placed.nodes,
        &routing.edges,
        &annotations,
        input.options.limits.coord_bound,
    )?;

    // P9.2: Quality metrics audit.
    let quality = compute_quality_metrics(&QualityAuditInput {
        scene: &scene,
        bounds,
        containers: &placed.containers,
        nodes: &placed.nodes,
        edges: &routing.edges,
        annotations: &annotations,
        diagnostics: &diagnostics,
        fallback_routes: routing.fallback_count,
        label_search_checks: label_summary.checks,
        label_search_budget_exhausted: label_summary.budget_exhausted,
        limits: &input.options.limits,
    });

    let stats = LayoutStats {
        crossing_sweeps_run: placed.sweeps_run,
        pin_push_iterations: input.pin_push_iterations,
        router_grid_step: routing.router_grid_step,
        router_cells_expanded: routing.cells_expanded,
        fallback_route_count: routing.fallback_count,
        nudged_segments,
    };

    Ok(LayoutResult {
        page_id: meta.canonical.pages[page_idx].id.clone(),
        layout_version: LAYOUT_ENGINE_VERSION,
        options_hash: meta.options_hash.clone(),
        topology_fingerprint: meta.topology_fp.clone(),
        full_fingerprint: meta.full_fp.clone(),
        bounds,
        containers: placed.containers,
        nodes: placed.nodes,
        edges: routing.edges,
        annotations,
        hidden_ids: scene.hidden_ids,
        diagnostics,
        stats,
        quality,
    })
}

/// Computes deterministic layout for every page in `doc` (in canonical page order).
pub fn layout_document(
    doc: &ArchitectureDocument,
    options: &LayoutOptions,
    measurer: &dyn TextMeasurer,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Vec<LayoutResult>, LayoutError> {
    options.validate()?;
    let cancel = CancelGuard::new(should_cancel);
    cancel.check()?;
    let meta = prepare_canonical_doc(doc, options)?;
    let mut results = Vec::with_capacity(meta.canonical.pages.len());
    for page_idx in 0..meta.canonical.pages.len() {
        results.push(layout_canonical_page(
            &meta, page_idx, options, measurer, &cancel,
        )?);
    }
    Ok(results)
}

fn compute_page_bounds(
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    edges: &BTreeMap<String, EdgeRoute>,
    annotations: &BTreeMap<String, AnnotationGeometry>,
    coord_bound: i32,
) -> Result<IntRect, LayoutError> {
    let mut acc: Option<IntRect> = None;
    let mut include = |r: IntRect| -> Result<(), LayoutError> {
        if r.is_empty() {
            return Ok(());
        }
        acc = Some(match acc {
            None => r,
            Some(prev) => prev.union_checked(r, coord_bound)?,
        });
        Ok(())
    };

    for c in containers.values() {
        include(c.outer_rect)?;
    }
    for n in nodes.values() {
        include(n.total_bounds())?;
    }
    for a in annotations.values() {
        include(a.rect)?;
    }
    for e in edges.values() {
        for &pt in &e.points {
            let pr = IntRect::new_checked(pt.x, pt.y, 1, 1, coord_bound)?;
            include(pr)?;
        }
        if let Some(lr) = e.label_rect {
            include(lr)?;
        }
    }

    Ok(acc.unwrap_or(IntRect::ZERO))
}

fn sync_updated_ports(
    updated: &BTreeMap<String, ResolvedEdgePorts>,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
) {
    if updated.is_empty() {
        return;
    }
    for n in nodes.values_mut() {
        for p in &mut n.ports {
            if let Some(up) = updated.get(&p.edge_id) {
                if p.is_source {
                    p.side = up.source_side;
                    p.point = up.source_point;
                    p.offset_permille = 500;
                } else {
                    p.side = up.target_side;
                    p.point = up.target_point;
                    p.offset_permille = 500;
                }
            }
        }
    }
    for c in containers.values_mut() {
        for p in &mut c.ports {
            if let Some(up) = updated.get(&p.edge_id) {
                if p.is_source {
                    p.side = up.source_side;
                    p.point = up.source_point;
                    p.offset_permille = 500;
                } else {
                    p.side = up.target_side;
                    p.point = up.target_point;
                    p.offset_permille = 500;
                }
            }
        }
    }
}

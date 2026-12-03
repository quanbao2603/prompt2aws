//! Pure deterministic Rust compound auto-layout & orthogonal edge routing engine (`p2a-layout`).
//!
//! Architecture invariants:
//! - Depends ONLY on `p2a-schema` (zero UI, network, filesystem, catalog, AWS SDK, or clock deps).
//! - All geometry is pure `i32` integer math; `f64` exists strictly inside `overrides.rs` (L4).
//! - Deterministic across native and `wasm32-unknown-unknown` targets (no `HashMap` iteration).
//! - Never mutates `ArchitectureDocument` or silently deletes/moves user-pinned `layout_overrides`.

pub mod codes;
#[cfg(feature = "debug-svg")]
pub mod debug_svg;
pub mod error;
pub mod geometry;
pub mod hierarchy;
mod labels;
mod layered;
pub mod limits;
pub mod metrics;
mod nudging;
mod overrides;
mod pack;
mod pins;
mod place;
mod ports;
pub mod quality;
mod rank;
pub mod result;
mod router;
mod scene;
pub mod text;

use std::collections::BTreeMap;

use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, validate_document,
    ArchitectureDocument, ValidationIssue,
};

#[cfg(feature = "debug-svg")]
pub use debug_svg::render_debug_svg;
pub use error::LayoutError;
pub use geometry::{IntPoint, IntRect, IntSize, Segment};
pub use limits::LayoutLimits;
pub use metrics::{container_has_header_icon, LayoutMetrics};
#[cfg(feature = "json-schema")]
pub use result::layout_result_json_schema;
pub use result::{
    AnnotationGeometry, AssignedPort, ContainerGeometry, EdgeRoute, HardQualityMetrics,
    LayoutOptions, LayoutQualityMetrics, LayoutResult, LayoutStats, NodeGeometry, RouteOrigin,
    SoftQualityMetrics, StabilityMode, LAYOUT_ENGINE_VERSION,
};
pub use text::{wrap_text, ApproxTextMeasurer, TextMeasurer, WrappedText};

use crate::hierarchy::Hierarchy;
use crate::labels::place_labels_and_annotations;
use crate::limits::CancelGuard;
use crate::nudging::nudge_collinear_edges;
use crate::overrides::parse_overrides;
use crate::pack::compute_hierarchical_placement;
use crate::pins::apply_pins_and_resolve_conflicts;
use crate::ports::assign_and_spread_ports;
use crate::quality::compute_quality_metrics;
use crate::router::route_all_edges;
use crate::scene::build_scene;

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

    // P0: Structural precondition + deterministic canonicalization (L2, L5).
    let pre_report = validate_document(doc);
    if pre_report.has_errors() {
        return Err(LayoutError::InvalidTopology { report: pre_report });
    }
    let canonical = canonicalize_document(doc);
    let page = canonical
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .ok_or_else(|| LayoutError::PageNotFound {
            page_id: page_id.to_string(),
        })?;

    let topology_fp =
        fingerprint_topology(&canonical).map_err(|_| LayoutError::InternalInvariant {
            detail: "failed to compute canonical topology fingerprint",
        })?;
    let full_fp = fingerprint_full(&canonical).map_err(|_| LayoutError::InternalInvariant {
        detail: "failed to compute canonical full fingerprint",
    })?;
    let options_hash = options.canonical_hash()?;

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
        &cancel,
        &mut diagnostics,
    )?;

    // P6: Apply user pins (node > container > auto), expand containers, resolve sibling overlaps.
    let pin_push_iterations = apply_pins_and_resolve_conflicts(
        &scene,
        &hierarchy,
        &mut placed.containers,
        &mut placed.nodes,
        &options.limits,
        &cancel,
        &mut diagnostics,
    )?;

    // P7: Assign and spread ports across nodes (body/label) and container borders.
    let resolved_ports = assign_and_spread_ports(
        &scene,
        &hierarchy,
        &mut placed.containers,
        &mut placed.nodes,
        &mut diagnostics,
    );

    // P8.1: Orthogonal adaptive-grid A* routing.
    let mut routing = route_all_edges(
        &scene,
        &hierarchy,
        &placed.containers,
        &placed.nodes,
        &resolved_ports,
        parsed_overrides.edge_routing,
        &options.limits,
        &cancel,
        &mut diagnostics,
    )?;

    // P8.2: Collinear segment nudging into parallel tracks.
    let nudged_segments = nudge_collinear_edges(
        &mut routing.edges,
        &placed.nodes,
        scene.metrics.track_spacing,
        &mut diagnostics,
    );

    // P9.1: Edge labels and annotations.
    let annotations = place_labels_and_annotations(
        &scene,
        &placed.containers,
        &placed.nodes,
        &mut routing.edges,
        &options.limits,
        &mut diagnostics,
    )?;

    // Compute overall bounding box (no automatic origin shift per D2).
    let bounds = compute_page_bounds(
        &placed.containers,
        &placed.nodes,
        &routing.edges,
        &annotations,
        options.limits.coord_bound,
    )?;

    // P9.2: Quality metrics audit.
    let quality = compute_quality_metrics(
        bounds,
        &placed.containers,
        &placed.nodes,
        &routing.edges,
        &annotations,
        &diagnostics,
        routing.fallback_count,
        &options.limits,
    );

    let stats = LayoutStats {
        crossing_sweeps_run: placed.sweeps_run,
        pin_push_iterations,
        router_grid_step: routing.router_grid_step,
        router_cells_expanded: routing.cells_expanded,
        fallback_route_count: routing.fallback_count,
        nudged_segments,
    };

    Ok(LayoutResult {
        page_id: page.id.clone(),
        layout_version: LAYOUT_ENGINE_VERSION,
        options_hash,
        topology_fingerprint: topology_fp,
        full_fingerprint: full_fp,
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
    let pre_report = validate_document(doc);
    if pre_report.has_errors() {
        return Err(LayoutError::InvalidTopology { report: pre_report });
    }
    let canonical = canonicalize_document(doc);
    let mut results = Vec::with_capacity(canonical.pages.len());
    for page in &canonical.pages {
        results.push(layout_page(
            &canonical,
            &page.id,
            options,
            measurer,
            should_cancel,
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

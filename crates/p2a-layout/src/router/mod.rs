//! P8: Deterministic adaptive-grid A* orthogonal edge router with 2-rect node obstacles,
//! container-interior masking for node->container edges, self-loops, pinned waypoint
//! orthogonalization, and controlled L/Z fallback.

mod astar;
mod fallback;
mod obstacles;
mod occupancy;
mod orthogonalize;

use std::collections::BTreeMap;

use p2a_schema::layout::{EdgeRoutingStyle, PortSide};
use p2a_schema::ValidationIssue;

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{simplify_orthogonal_polyline, IntPoint, IntRect};
use crate::hierarchy::{EdgeHierarchyKind, Hierarchy};
use crate::limits::{CancelGuard, LayoutLimits};
use crate::ports::ResolvedEdgePorts;
use crate::result::{ContainerGeometry, EdgeRoute, NodeGeometry, RouteOrigin};
use crate::scene::{Scene, SceneEdge};

use self::astar::{run_grid_astar, AStarRequest};
use self::fallback::{build_controlled_fallback_route, build_self_loop};
use self::obstacles::{
    polyline_intersects_unrelated_node, snap_port_to_grid_stub, EdgeObstacleContext,
};
use self::occupancy::OccupancyGrid;

#[allow(unused_imports)]
pub use self::orthogonalize::orthogonalize_waypoint_chain;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GridDir {
    East = 0,
    West = 1,
    South = 2,
    North = 3,
}

impl GridDir {
    pub(super) const ALL: [Self; 4] = [Self::East, Self::West, Self::South, Self::North];

    pub(super) const fn delta(self) -> (i32, i32) {
        match self {
            Self::East => (1, 0),
            Self::West => (-1, 0),
            Self::South => (0, 1),
            Self::North => (0, -1),
        }
    }

    pub(super) const fn from_port_side(side: PortSide) -> Self {
        match side {
            PortSide::Right => Self::East,
            PortSide::Left => Self::West,
            PortSide::Bottom => Self::South,
            PortSide::Top => Self::North,
        }
    }

    pub(super) const fn opposite(self) -> Self {
        match self {
            Self::East => Self::West,
            Self::West => Self::East,
            Self::South => Self::North,
            Self::North => Self::South,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct GridSpec {
    pub step: i32,
    pub ox: i32,
    pub oy: i32,
    pub w: i32,
    pub h: i32,
}

impl GridSpec {
    pub(super) const fn cell_point(self, gx: i32, gy: i32) -> IntPoint {
        IntPoint::new(self.ox + gx * self.step, self.oy + gy * self.step)
    }

    pub(super) fn cell_count(self) -> usize {
        (self.w as usize).saturating_mul(self.h as usize)
    }
}

pub struct RouteRequest<'a> {
    pub scene: &'a Scene,
    pub hierarchy: &'a Hierarchy,
    pub containers: &'a BTreeMap<String, ContainerGeometry>,
    pub nodes: &'a BTreeMap<String, NodeGeometry>,
    pub ports: &'a BTreeMap<String, ResolvedEdgePorts>,
    pub edge_routing_style: EdgeRoutingStyle,
    pub limits: &'a LayoutLimits,
    pub cancel: &'a CancelGuard<'a>,
}

#[derive(Debug, Clone)]
pub struct RoutingOutput {
    pub edges: BTreeMap<String, EdgeRoute>,
    pub router_grid_step: i32,
    pub cells_expanded: usize,
    pub fallback_count: usize,
}

struct RouteAccum<'a> {
    grid: GridSpec,
    canvas: IntRect,
    occ: OccupancyGrid,
    total_expanded: usize,
    fallback_count: usize,
    diagnostics: &'a mut Vec<ValidationIssue>,
}

pub fn route_all_edges(
    req: &RouteRequest<'_>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<RoutingOutput, LayoutError> {
    if matches!(req.edge_routing_style, EdgeRoutingStyle::Bezier) && !req.scene.edges.is_empty() {
        diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_ROUTING_STYLE_FALLBACK,
            "layout_overrides.theme.edge_routing",
            "bezier edge routing falls back to orthogonal geometry in layout engine v1",
        ));
    }

    let canvas = compute_routing_canvas(req)?;
    let grid = choose_adaptive_grid(canvas, req.scene.grid, req.limits.max_router_cells);
    let ordered_edge_ids = order_edges_by_span(req.scene, req.ports);

    let mut acc = RouteAccum {
        grid,
        canvas,
        occ: OccupancyGrid::new(grid),
        total_expanded: 0,
        fallback_count: 0,
        diagnostics,
    };
    let mut routes: BTreeMap<String, EdgeRoute> = BTreeMap::new();

    for edge_id in ordered_edge_ids {
        req.cancel.check()?;
        let (Some(se), Some(ep)) = (req.scene.edges.get(&edge_id), req.ports.get(&edge_id)) else {
            continue;
        };
        let route = route_single_edge(se, ep, req, &mut acc)?;
        routes.insert(edge_id, route);
    }

    Ok(RoutingOutput {
        edges: routes,
        router_grid_step: grid.step,
        cells_expanded: acc.total_expanded,
        fallback_count: acc.fallback_count,
    })
}

fn route_single_edge(
    se: &SceneEdge,
    ep: &ResolvedEdgePorts,
    req: &RouteRequest<'_>,
    acc: &mut RouteAccum<'_>,
) -> Result<EdgeRoute, LayoutError> {
    // 1) Straight routing mode
    if matches!(req.edge_routing_style, EdgeRoutingStyle::Straight) && se.ov.waypoints.is_empty() {
        return Ok(make_edge_route(
            se,
            ep,
            vec![ep.source_point, ep.target_point],
            RouteOrigin::AutoStraight,
        ));
    }

    // 2) User-pinned waypoints: orthogonalize only, do not re-route.
    if !se.ov.waypoints.is_empty() {
        let mut raw = Vec::with_capacity(se.ov.waypoints.len() + 2);
        raw.push(ep.source_point);
        raw.extend(se.ov.waypoints.iter().copied());
        raw.push(ep.target_point);
        let ortho = orthogonalize_waypoint_chain(&raw);
        if polyline_intersects_unrelated_node(
            &ortho,
            &se.effective_from,
            &se.effective_to,
            req.nodes,
        ) {
            acc.diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_PINNED_ROUTE_CROSSES_NODE,
                format!("layout_overrides.edges.{}.waypoints", se.id),
                format!(
                    "pinned edge '{}' crosses an unrelated node; user waypoints preserved",
                    se.id
                ),
            ));
        }
        return Ok(make_edge_route(se, ep, ortho, RouteOrigin::PinnedWaypoints));
    }

    // 3) Self-loop (`effective_from == effective_to`)
    let is_self_loop = req
        .hierarchy
        .edge_info
        .get(&se.id)
        .is_some_and(|i| i.kind == EdgeHierarchyKind::SelfLoop);
    if is_self_loop {
        let loop_pts = build_self_loop(
            &se.effective_from,
            ep.source_point,
            ep.target_point,
            req.scene.metrics.clearance.max(24),
            req.containers,
            req.nodes,
        );
        return Ok(make_edge_route(
            se,
            ep,
            loop_pts,
            RouteOrigin::AutoOrthogonal,
        ));
    }

    // 4) Adaptive-grid orthogonal A* routing with controlled L/Z fallback.
    route_auto_orthogonal(se, ep, req, acc)
}

fn route_auto_orthogonal(
    se: &SceneEdge,
    ep: &ResolvedEdgePorts,
    req: &RouteRequest<'_>,
    acc: &mut RouteAccum<'_>,
) -> Result<EdgeRoute, LayoutError> {
    let ctx = EdgeObstacleContext::build(
        se,
        req.hierarchy,
        req.containers,
        req.nodes,
        req.scene.metrics.clearance,
    );
    let (start_stub, start_cell) = snap_port_to_grid_stub(
        ep.source_point,
        ep.source_side,
        acc.grid,
        &ctx,
        req.scene.metrics.clearance,
    );
    let (end_stub, goal_cell) = snap_port_to_grid_stub(
        ep.target_point,
        ep.target_side,
        acc.grid,
        &ctx,
        req.scene.metrics.clearance,
    );

    let start_dir = GridDir::from_port_side(ep.source_side);
    let goal_entry_dir = GridDir::from_port_side(ep.target_side).opposite();

    // Attempt 1: Full A* with hard obstacles + soft penalties.
    let mut astar_req = AStarRequest {
        start: start_cell,
        goal: goal_cell,
        start_dir,
        goal_entry_dir,
        grid: acc.grid,
        ctx: &ctx,
        occ: &acc.occ,
        use_soft_penalties: true,
        max_expansions: req.limits.max_astar_expansions_per_edge,
        cancel: req.cancel,
    };
    let mut astar_res = run_grid_astar(&astar_req)?;
    acc.total_expanded = acc.total_expanded.saturating_add(astar_res.expanded);

    // Attempt 2: Relax soft penalties (keep hard node obstacles!) if Attempt 1 failed.
    if astar_res.path.is_none() {
        astar_req.use_soft_penalties = false;
        astar_res = run_grid_astar(&astar_req)?;
        acc.total_expanded = acc.total_expanded.saturating_add(astar_res.expanded);
    }

    let (points, origin) = if let Some(grid_cells) = astar_res.path {
        acc.occ.record_cells(&grid_cells);
        let mut full_pts = start_stub;
        for (gx, gy) in grid_cells {
            full_pts.push(acc.grid.cell_point(gx, gy));
        }
        for pt in end_stub.into_iter().rev() {
            full_pts.push(pt);
        }
        let cleaned = simplify_orthogonal_polyline(orthogonalize_waypoint_chain(&full_pts));
        (cleaned, RouteOrigin::AutoOrthogonal)
    } else {
        // Controlled L/Z fallback (never silent).
        acc.fallback_count += 1;
        acc.diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_ROUTE_FALLBACK,
            format!("topology.edges.{}", se.id),
            format!(
                "orthogonal A* exceeded budget for edge '{}'; used controlled L/Z fallback",
                se.id
            ),
        ));
        let fb = build_controlled_fallback_route(
            (ep.source_point, ep.source_side),
            (ep.target_point, ep.target_side),
            req.scene.metrics.clearance,
            &ctx,
            acc.canvas,
        );
        (fb, RouteOrigin::FallbackOrthogonal)
    };

    Ok(make_edge_route(se, ep, points, origin))
}

fn make_edge_route(
    se: &SceneEdge,
    ep: &ResolvedEdgePorts,
    points: Vec<IntPoint>,
    origin: RouteOrigin,
) -> EdgeRoute {
    EdgeRoute {
        id: se.id.clone(),
        from: se.from.clone(),
        to: se.to.clone(),
        effective_from: se.effective_from.clone(),
        effective_to: se.effective_to.clone(),
        points,
        source_side: ep.source_side,
        target_side: ep.target_side,
        origin,
        label_rect: None,
        label_lines: se.label_lines.clone(),
        color: se.ov.color.clone(),
    }
}

fn compute_routing_canvas(req: &RouteRequest<'_>) -> Result<IntRect, LayoutError> {
    let margin = (req.scene.grid * 6).max(48);
    let mut canvas_opt: Option<IntRect> = None;
    for c in req.containers.values() {
        canvas_opt = Some(match canvas_opt {
            None => c.outer_rect,
            Some(acc) => acc.union_checked(c.outer_rect, req.limits.coord_bound)?,
        });
    }
    for n in req.nodes.values() {
        let tb = n.total_bounds();
        canvas_opt = Some(match canvas_opt {
            None => tb,
            Some(acc) => acc.union_checked(tb, req.limits.coord_bound)?,
        });
    }
    canvas_opt
        .unwrap_or_else(|| IntRect::new(0, 0, 200, 200))
        .inflate_checked(margin, margin, req.limits.coord_bound)
}

fn choose_adaptive_grid(canvas: IntRect, base_grid: i32, max_cells: usize) -> GridSpec {
    let mut step = base_grid.max(4);
    for _ in 0..8 {
        let ox = canvas.x.div_euclid(step) * step;
        let oy = canvas.y.div_euclid(step) * step;
        let gw = ((canvas.right() - ox) / step) + 2;
        let gh = ((canvas.bottom() - oy) / step) + 2;
        let cells = (gw.max(1) as usize).saturating_mul(gh.max(1) as usize);
        if cells <= max_cells {
            return GridSpec {
                step,
                ox,
                oy,
                w: gw.max(2),
                h: gh.max(2),
            };
        }
        step = step.saturating_mul(2);
    }
    let ox = canvas.x.div_euclid(step) * step;
    let oy = canvas.y.div_euclid(step) * step;
    let gw = (((canvas.right() - ox) / step) + 2).max(2);
    let gh = (((canvas.bottom() - oy) / step) + 2).max(2);
    GridSpec {
        step,
        ox,
        oy,
        w: gw,
        h: gh,
    }
}

fn order_edges_by_span(scene: &Scene, ports: &BTreeMap<String, ResolvedEdgePorts>) -> Vec<String> {
    let mut ordered_edge_ids: Vec<String> = scene.edges.keys().cloned().collect();
    ordered_edge_ids.sort_by(|a, b| {
        let da = ports
            .get(a)
            .map(|p| p.source_point.manhattan_distance(p.target_point))
            .unwrap_or(0);
        let db = ports
            .get(b)
            .map(|p| p.source_point.manhattan_distance(p.target_point))
            .unwrap_or(0);
        da.cmp(&db).then_with(|| a.cmp(b))
    });
    ordered_edge_ids
}

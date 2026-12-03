//! P8: Deterministic adaptive-grid A* orthogonal edge router with 2-rect node obstacles,
//! container-interior masking for node->container edges, self-loops, pinned waypoint
//! orthogonalization, and controlled L/Z fallback.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use p2a_schema::layout::{EdgeRoutingStyle, PortSide};
use p2a_schema::ValidationIssue;

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{simplify_orthogonal_polyline, IntPoint, IntRect, Segment};
use crate::hierarchy::{EdgeHierarchyKind, Hierarchy};
use crate::limits::{CancelGuard, LayoutLimits};
use crate::ports::ResolvedEdgePorts;
use crate::result::{ContainerGeometry, EdgeRoute, NodeGeometry, RouteOrigin};
use crate::scene::Scene;

const COST_STEP: i32 = 1;
const COST_BEND: i32 = 12;
const COST_CROSS_EDGE: i32 = 10;
const COST_ALONG_EDGE: i32 = 40;
const COST_NEAR_OBSTACLE: i32 = 3;
const COST_CONTAINER_HEADER: i32 = 50;
const COST_CONTAINER_BORDER_ALONG: i32 = 20;
const COST_CONTAINER_BORDER_CROSS: i32 = 4;
const COST_LEAVE_LCA: i32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum GridDir {
    East = 0,
    West = 1,
    South = 2,
    North = 3,
}

impl GridDir {
    const ALL: [Self; 4] = [Self::East, Self::West, Self::South, Self::North];

    const fn delta(self) -> (i32, i32) {
        match self {
            Self::East => (1, 0),
            Self::West => (-1, 0),
            Self::South => (0, 1),
            Self::North => (0, -1),
        }
    }

    const fn from_port_side(side: PortSide) -> Self {
        match side {
            PortSide::Right => Self::East,
            PortSide::Left => Self::West,
            PortSide::Bottom => Self::South,
            PortSide::Top => Self::North,
        }
    }

    const fn opposite(self) -> Self {
        match self {
            Self::East => Self::West,
            Self::West => Self::East,
            Self::South => Self::North,
            Self::North => Self::South,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RoutingOutput {
    pub edges: BTreeMap<String, EdgeRoute>,
    pub router_grid_step: i32,
    pub cells_expanded: usize,
    pub fallback_count: usize,
}

#[allow(clippy::too_many_arguments)]
pub fn route_all_edges(
    scene: &Scene,
    hierarchy: &Hierarchy,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    ports: &BTreeMap<String, ResolvedEdgePorts>,
    edge_routing_style: EdgeRoutingStyle,
    limits: &LayoutLimits,
    cancel: &CancelGuard<'_>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<RoutingOutput, LayoutError> {
    if matches!(edge_routing_style, EdgeRoutingStyle::Bezier) && !scene.edges.is_empty() {
        diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_ROUTING_STYLE_FALLBACK,
            "layout_overrides.theme.edge_routing",
            "bezier edge routing falls back to orthogonal geometry in layout engine v1",
        ));
    }

    // Compute overall routing bounds and adaptive grid step (8 -> 16 -> 32 -> 64).
    let margin = (scene.grid * 6).max(48);
    let mut canvas_opt: Option<IntRect> = None;
    for c in containers.values() {
        canvas_opt = Some(match canvas_opt {
            None => c.outer_rect,
            Some(acc) => acc.union_checked(c.outer_rect, limits.coord_bound)?,
        });
    }
    for n in nodes.values() {
        let tb = n.total_bounds();
        canvas_opt = Some(match canvas_opt {
            None => tb,
            Some(acc) => acc.union_checked(tb, limits.coord_bound)?,
        });
    }
    let canvas = canvas_opt
        .unwrap_or_else(|| IntRect::new(0, 0, 200, 200))
        .inflate_checked(margin, margin, limits.coord_bound)?;

    let (grid_step, grid_origin_x, grid_origin_y, grid_w, grid_h) =
        choose_adaptive_grid(canvas, scene.grid, limits.max_router_cells);

    // Order edges: shortest Manhattan span first, tie-break by edge ID.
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

    // Track occupied horizontal/vertical grid segments & crossings in flat O(1) bitmasks.
    // Bit 0: horizontal segment (gx, gy)-(gx+1, gy)
    // Bit 1: vertical segment (gx, gy)-(gx, gy+1)
    // Bit 2: horizontal cell visit (gx, gy)
    // Bit 3: vertical cell visit (gx, gy)
    let grid_cells_len = (grid_w as usize).saturating_mul(grid_h as usize);
    let mut occ_grid: Vec<u8> = vec![0u8; grid_cells_len];

    let mut routes: BTreeMap<String, EdgeRoute> = BTreeMap::new();
    let mut total_expanded = 0usize;
    let mut fallback_count = 0usize;

    for edge_id in ordered_edge_ids {
        cancel.check()?;
        let Some(se) = scene.edges.get(&edge_id) else {
            continue;
        };
        let Some(ep) = ports.get(&edge_id) else {
            continue;
        };

        // 1) Straight routing mode
        if matches!(edge_routing_style, EdgeRoutingStyle::Straight) && se.ov.waypoints.is_empty() {
            routes.insert(
                edge_id.clone(),
                EdgeRoute {
                    id: se.id.clone(),
                    from: se.from.clone(),
                    to: se.to.clone(),
                    effective_from: se.effective_from.clone(),
                    effective_to: se.effective_to.clone(),
                    points: vec![ep.source_point, ep.target_point],
                    source_side: ep.source_side,
                    target_side: ep.target_side,
                    origin: RouteOrigin::AutoStraight,
                    label_rect: None,
                    label_lines: se.label_lines.clone(),
                    color: se.ov.color.clone(),
                },
            );
            continue;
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
                nodes,
            ) {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_PINNED_ROUTE_CROSSES_NODE,
                    format!("layout_overrides.edges.{edge_id}.waypoints"),
                    format!(
                        "pinned edge '{edge_id}' crosses an unrelated node; user waypoints preserved"
                    ),
                ));
            }
            routes.insert(
                edge_id.clone(),
                EdgeRoute {
                    id: se.id.clone(),
                    from: se.from.clone(),
                    to: se.to.clone(),
                    effective_from: se.effective_from.clone(),
                    effective_to: se.effective_to.clone(),
                    points: ortho,
                    source_side: ep.source_side,
                    target_side: ep.target_side,
                    origin: RouteOrigin::PinnedWaypoints,
                    label_rect: None,
                    label_lines: se.label_lines.clone(),
                    color: se.ov.color.clone(),
                },
            );
            continue;
        }

        // 3) Self-loop (`effective_from == effective_to`)
        let is_self_loop = hierarchy
            .edge_info
            .get(&edge_id)
            .is_some_and(|i| i.kind == EdgeHierarchyKind::SelfLoop);
        if is_self_loop {
            let loop_pts = build_self_loop(
                &se.effective_from,
                ep.source_point,
                ep.target_point,
                scene.metrics.clearance.max(24),
                containers,
                nodes,
            );
            routes.insert(
                edge_id.clone(),
                EdgeRoute {
                    id: se.id.clone(),
                    from: se.from.clone(),
                    to: se.to.clone(),
                    effective_from: se.effective_from.clone(),
                    effective_to: se.effective_to.clone(),
                    points: loop_pts,
                    source_side: ep.source_side,
                    target_side: ep.target_side,
                    origin: RouteOrigin::AutoOrthogonal,
                    label_rect: None,
                    label_lines: se.label_lines.clone(),
                    color: se.ov.color.clone(),
                },
            );
            continue;
        }

        // 4) Build per-edge hard obstacles and soft-cost context.
        let ctx =
            EdgeObstacleContext::build(se, hierarchy, containers, nodes, scene.metrics.clearance);

        // Compute outward orthogonal stub from port to valid grid cell.
        let (start_stub, start_cell) = snap_port_to_grid_stub(
            ep.source_point,
            ep.source_side,
            grid_origin_x,
            grid_origin_y,
            grid_step,
            grid_w,
            grid_h,
            &ctx,
            scene.metrics.clearance,
        );
        let (end_stub, goal_cell) = snap_port_to_grid_stub(
            ep.target_point,
            ep.target_side,
            grid_origin_x,
            grid_origin_y,
            grid_step,
            grid_w,
            grid_h,
            &ctx,
            scene.metrics.clearance,
        );

        let start_dir = GridDir::from_port_side(ep.source_side);
        let goal_entry_dir = GridDir::from_port_side(ep.target_side).opposite();

        // Attempt 1: Full A* with hard obstacles + soft penalties.
        let mut astar_res = run_grid_astar(
            start_cell,
            goal_cell,
            start_dir,
            goal_entry_dir,
            grid_origin_x,
            grid_origin_y,
            grid_step,
            grid_w,
            grid_h,
            &ctx,
            &occ_grid,
            true,
            limits.max_astar_expansions_per_edge,
            cancel,
        )?;
        total_expanded = total_expanded.saturating_add(astar_res.expanded);

        // Attempt 2: Relax soft penalties (keep hard node obstacles!) if Attempt 1 failed.
        if astar_res.path.is_none() {
            astar_res = run_grid_astar(
                start_cell,
                goal_cell,
                start_dir,
                goal_entry_dir,
                grid_origin_x,
                grid_origin_y,
                grid_step,
                grid_w,
                grid_h,
                &ctx,
                &occ_grid,
                false,
                limits.max_astar_expansions_per_edge,
                cancel,
            )?;
            total_expanded = total_expanded.saturating_add(astar_res.expanded);
        }

        let (points, origin) = if let Some(grid_cells) = astar_res.path {
            record_grid_occupancy(&grid_cells, grid_w as usize, &mut occ_grid);
            let mut full_pts = start_stub;
            for (gx, gy) in grid_cells {
                full_pts.push(IntPoint::new(
                    grid_origin_x + gx * grid_step,
                    grid_origin_y + gy * grid_step,
                ));
            }
            for pt in end_stub.into_iter().rev() {
                full_pts.push(pt);
            }
            let cleaned = simplify_orthogonal_polyline(orthogonalize_waypoint_chain(&full_pts));
            (cleaned, RouteOrigin::AutoOrthogonal)
        } else {
            // Controlled L/Z fallback (never silent).
            fallback_count += 1;
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_ROUTE_FALLBACK,
                format!("topology.edges.{edge_id}"),
                format!(
                    "orthogonal A* exceeded budget for edge '{edge_id}'; used controlled L/Z fallback"
                ),
            ));
            let fb = build_controlled_fallback_route(
                ep.source_point,
                ep.source_side,
                ep.target_point,
                ep.target_side,
                scene.metrics.clearance,
                &ctx,
                canvas,
            );
            (fb, RouteOrigin::FallbackOrthogonal)
        };

        routes.insert(
            edge_id.clone(),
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
            },
        );
    }

    Ok(RoutingOutput {
        edges: routes,
        router_grid_step: grid_step,
        cells_expanded: total_expanded,
        fallback_count,
    })
}

fn choose_adaptive_grid(
    canvas: IntRect,
    base_grid: i32,
    max_cells: usize,
) -> (i32, i32, i32, i32, i32) {
    let mut step = base_grid.max(4);
    for _ in 0..8 {
        let ox = canvas.x.div_euclid(step) * step;
        let oy = canvas.y.div_euclid(step) * step;
        let gw = ((canvas.right() - ox) / step) + 2;
        let gh = ((canvas.bottom() - oy) / step) + 2;
        let cells = (gw.max(1) as usize).saturating_mul(gh.max(1) as usize);
        if cells <= max_cells {
            return (step, ox, oy, gw.max(2), gh.max(2));
        }
        step = step.saturating_mul(2);
    }
    let ox = canvas.x.div_euclid(step) * step;
    let oy = canvas.y.div_euclid(step) * step;
    let gw = (((canvas.right() - ox) / step) + 2).max(2);
    let gh = (((canvas.bottom() - oy) / step) + 2).max(2);
    (step, ox, oy, gw, gh)
}

struct EdgeObstacleContext {
    hard_rects: Vec<IntRect>,
    near_rects: Vec<IntRect>,
    header_rects: Vec<IntRect>,
    container_outers: Vec<IntRect>,
    lca_rect: Option<IntRect>,
}

impl EdgeObstacleContext {
    fn build(
        edge: &crate::scene::SceneEdge,
        hierarchy: &Hierarchy,
        containers: &BTreeMap<String, ContainerGeometry>,
        nodes: &BTreeMap<String, NodeGeometry>,
        clearance: i32,
    ) -> Self {
        let mut hard_rects = Vec::new();
        let mut near_rects = Vec::new();
        let mut header_rects = Vec::new();
        let mut container_outers = Vec::new();

        // All nodes have 2-rect obstacles (body + label).
        // Even endpoints are marked hard for the *interior* A* grid so routes never loop back through them.
        for n in nodes.values() {
            hard_rects.push(n.body_rect);
            if !n.label_rect.is_empty() {
                hard_rects.push(n.label_rect);
            }
            let is_endpoint = n.id == edge.effective_from || n.id == edge.effective_to;
            if !is_endpoint {
                near_rects.push(IntRect::new(
                    n.body_rect.x.saturating_sub(clearance),
                    n.body_rect.y.saturating_sub(clearance),
                    n.body_rect.w.saturating_add(clearance * 2),
                    n.body_rect.h.saturating_add(clearance * 2),
                ));
                if !n.label_rect.is_empty() {
                    near_rects.push(IntRect::new(
                        n.label_rect.x.saturating_sub(clearance),
                        n.label_rect.y.saturating_sub(clearance),
                        n.label_rect.w.saturating_add(clearance * 2),
                        n.label_rect.h.saturating_add(clearance * 2),
                    ));
                }
            }
        }

        let is_anc_desc = hierarchy
            .edge_info
            .get(&edge.id)
            .is_some_and(|i| i.kind == EdgeHierarchyKind::AncestorDescendant);

        for c in containers.values() {
            container_outers.push(c.outer_rect);
            let is_target_container = c.id == edge.effective_to;
            let is_source_container = c.id == edge.effective_from;

            // Node -> Container (e.g. e09) or Container -> external Node: block container interior
            // so the edge enters from the outside boundary!
            if (is_target_container || is_source_container) && !is_anc_desc {
                hard_rects.push(c.outer_rect);
            } else {
                header_rects.push(c.header_rect);
            }
        }

        let lca_rect = hierarchy
            .edge_info
            .get(&edge.id)
            .and_then(|i| i.lca_scope.as_ref())
            .and_then(|cid| containers.get(cid))
            .map(|cg| cg.outer_rect);

        Self {
            hard_rects,
            near_rects,
            header_rects,
            container_outers,
            lca_rect,
        }
    }

    fn point_inside_hard(&self, p: IntPoint) -> bool {
        self.hard_rects.iter().any(|r| r.contains_point_strict(p))
    }

    fn segment_hits_hard(&self, a: IntPoint, b: IntPoint) -> bool {
        let seg = Segment::new(a, b);
        self.hard_rects
            .iter()
            .any(|r| seg.orthogonal_intersects_rect_interior(*r))
    }
}

fn segment_runs_along_border(seg: Segment, r: IntRect) -> bool {
    if seg.is_horizontal() && (seg.a.y == r.y || seg.a.y == r.bottom()) {
        let s0 = seg.a.x.min(seg.b.x);
        let s1 = seg.a.x.max(seg.b.x);
        s0.max(r.x) < s1.min(r.right())
    } else if seg.is_vertical() && (seg.a.x == r.x || seg.a.x == r.right()) {
        let s0 = seg.a.y.min(seg.b.y);
        let s1 = seg.a.y.max(seg.b.y);
        s0.max(r.y) < s1.min(r.bottom())
    } else {
        false
    }
}

fn segment_crosses_border(seg: Segment, r: IntRect) -> bool {
    let a_in = r.contains_point_strict(seg.a);
    let b_in = r.contains_point_strict(seg.b);
    a_in != b_in
}

#[allow(clippy::too_many_arguments)]
fn snap_port_to_grid_stub(
    port: IntPoint,
    side: PortSide,
    ox: i32,
    oy: i32,
    step: i32,
    gw: i32,
    gh: i32,
    ctx: &EdgeObstacleContext,
    clearance: i32,
) -> (Vec<IntPoint>, (i32, i32)) {
    let (dx, dy) = GridDir::from_port_side(side).delta();
    let push = clearance.max(step);

    // Search along outward ray for the first free grid cell whose stub doesn't hit a hard obstacle.
    for mult in 1..=6 {
        let probe_x = port.x.saturating_add(dx * push * mult);
        let probe_y = port.y.saturating_add(dy * push * mult);
        let gx = ((probe_x - ox + step / 2) / step).clamp(0, gw - 1);
        let gy = ((probe_y - oy + step / 2) / step).clamp(0, gh - 1);
        let gp = IntPoint::new(ox + gx * step, oy + gy * step);

        if ctx.point_inside_hard(gp) {
            continue;
        }
        // Build orthogonal stub from port -> mid -> gp leaving along `side`.
        let mid = match side {
            PortSide::Left | PortSide::Right => IntPoint::new(gp.x, port.y),
            PortSide::Top | PortSide::Bottom => IntPoint::new(port.x, gp.y),
        };
        if !ctx.segment_hits_hard(port, mid) && !ctx.segment_hits_hard(mid, gp) {
            let mut stub = vec![port];
            if mid != port && mid != gp {
                stub.push(mid);
            }
            return (stub, (gx, gy));
        }
    }

    // Fallback nearest clamped cell along outward direction.
    let probe_x = port.x.saturating_add(dx * push);
    let probe_y = port.y.saturating_add(dy * push);
    let gx = ((probe_x - ox + step / 2) / step).clamp(0, gw - 1);
    let gy = ((probe_y - oy + step / 2) / step).clamp(0, gh - 1);
    (vec![port], (gx, gy))
}

struct AStarResult {
    path: Option<Vec<(i32, i32)>>,
    expanded: usize,
}

#[allow(clippy::too_many_arguments)]
fn run_grid_astar(
    start: (i32, i32),
    goal: (i32, i32),
    start_dir: GridDir,
    goal_entry_dir: GridDir,
    ox: i32,
    oy: i32,
    step: i32,
    gw: i32,
    gh: i32,
    ctx: &EdgeObstacleContext,
    occ_grid: &[u8],
    use_soft_penalties: bool,
    max_expansions: usize,
    cancel: &CancelGuard<'_>,
) -> Result<AStarResult, LayoutError> {
    if start == goal {
        return Ok(AStarResult {
            path: Some(vec![start]),
            expanded: 0,
        });
    }

    let gw_usize = gw as usize;
    let gh_usize = gh as usize;
    let num_cells = gw_usize.saturating_mul(gh_usize);

    // Precompute O(1) blocked-cell bitmap and per-cell near/header/LCA soft costs once per edge.
    let mut blocked_cell = vec![false; num_cells];
    for r in &ctx.hard_rects {
        let gx0 = ((r.x - ox) / step).max(0).min(gw - 1);
        let gx1 = ((r.right() - ox) / step + 1).max(0).min(gw - 1);
        let gy0 = ((r.y - oy) / step).max(0).min(gh - 1);
        let gy1 = ((r.bottom() - oy) / step + 1).max(0).min(gh - 1);
        for gy in gy0..=gy1 {
            let py = oy + gy * step;
            if py <= r.y || py >= r.bottom() {
                continue;
            }
            let row_base = (gy as usize) * gw_usize;
            for gx in gx0..=gx1 {
                let px = ox + gx * step;
                if px > r.x && px < r.right() {
                    blocked_cell[row_base + (gx as usize)] = true;
                }
            }
        }
    }

    let mut cell_soft_cost = vec![0i32; num_cells];
    if use_soft_penalties {
        let mut near_mark = vec![false; num_cells];
        for r in &ctx.near_rects {
            let gx0 = ((r.x - ox) / step).max(0).min(gw - 1);
            let gx1 = ((r.right() - ox) / step + 1).max(0).min(gw - 1);
            let gy0 = ((r.y - oy) / step).max(0).min(gh - 1);
            let gy1 = ((r.bottom() - oy) / step + 1).max(0).min(gh - 1);
            for gy in gy0..=gy1 {
                let py = oy + gy * step;
                if py < r.y || py > r.bottom() {
                    continue;
                }
                let row_base = (gy as usize) * gw_usize;
                for gx in gx0..=gx1 {
                    let px = ox + gx * step;
                    if px >= r.x && px <= r.right() {
                        near_mark[row_base + (gx as usize)] = true;
                    }
                }
            }
        }
        let mut header_mark = vec![false; num_cells];
        for r in &ctx.header_rects {
            let gx0 = ((r.x - ox) / step).max(0).min(gw - 1);
            let gx1 = ((r.right() - ox) / step + 1).max(0).min(gw - 1);
            let gy0 = ((r.y - oy) / step).max(0).min(gh - 1);
            let gy1 = ((r.bottom() - oy) / step + 1).max(0).min(gh - 1);
            for gy in gy0..=gy1 {
                let py = oy + gy * step;
                if py <= r.y || py >= r.bottom() {
                    continue;
                }
                let row_base = (gy as usize) * gw_usize;
                for gx in gx0..=gx1 {
                    let px = ox + gx * step;
                    if px > r.x && px < r.right() {
                        header_mark[row_base + (gx as usize)] = true;
                    }
                }
            }
        }
        for idx in 0..num_cells {
            let mut c = 0i32;
            if near_mark[idx] {
                c += COST_NEAR_OBSTACLE;
            }
            if header_mark[idx] {
                c += COST_CONTAINER_HEADER;
            }
            cell_soft_cost[idx] = c;
        }
    }

    // State index: ((gy * gw + gx) * 4 + dir)
    let total_states = num_cells.saturating_mul(4);
    let mut best_g: Vec<i32> = vec![i32::MAX; total_states];
    let mut parent: Vec<u32> = vec![u32::MAX; total_states];

    let encode = |x: i32, y: i32, d: GridDir| -> usize {
        (((y as usize) * gw_usize + (x as usize)) * 4) + (d as usize)
    };
    let heuristic = |x: i32, y: i32| -> i32 {
        ((x - goal.0).abs() + (y - goal.1).abs()).saturating_mul(COST_STEP)
    };

    // Priority queue: Reverse((f, g, gy, gx, dir_idx)) -> 100% deterministic tie-breaking!
    type OpenEntry = Reverse<(i32, i32, i32, i32, u8)>;
    let mut open: BinaryHeap<OpenEntry> = BinaryHeap::new();
    let start_idx = encode(start.0, start.1, start_dir);
    best_g[start_idx] = 0;
    open.push(Reverse((
        heuristic(start.0, start.1),
        0,
        start.1,
        start.0,
        start_dir as u8,
    )));

    let mut expanded = 0usize;
    let mut goal_state_idx: Option<usize> = None;

    while let Some(Reverse((_f, g, cy, cx, d_u8))) = open.pop() {
        if expanded.is_multiple_of(256) {
            cancel.check()?;
        }
        let dir = GridDir::ALL[d_u8 as usize];
        let cur_idx = encode(cx, cy, dir);
        if g > best_g[cur_idx] {
            continue;
        }
        if (cx, cy) == goal {
            goal_state_idx = Some(cur_idx);
            break;
        }
        expanded += 1;
        if expanded > max_expansions {
            break;
        }

        let cur_pt = IntPoint::new(ox + cx * step, oy + cy * step);

        for ndir in GridDir::ALL {
            // Avoid immediate 180-degree reversal.
            if ndir == dir.opposite() {
                continue;
            }
            let (ddx, ddy) = ndir.delta();
            let nx = cx + ddx;
            let ny = cy + ddy;
            if nx < 0 || ny < 0 || nx >= gw || ny >= gh {
                continue;
            }
            let next_cell = (ny as usize) * gw_usize + (nx as usize);
            if (nx, ny) != goal && blocked_cell[next_cell] {
                continue;
            }
            let next_pt = IntPoint::new(ox + nx * step, oy + ny * step);

            // Hard obstacle segment check (protects against stepping across thin rects when step > rect_dim).
            if ctx.segment_hits_hard(cur_pt, next_pt) {
                continue;
            }

            let mut step_cost = COST_STEP;
            if ndir != dir {
                step_cost += COST_BEND;
            }
            if (nx, ny) == goal && ndir != goal_entry_dir {
                step_cost += COST_BEND / 2;
            }

            if use_soft_penalties {
                let is_horiz = matches!(ndir, GridDir::East | GridDir::West);
                if is_horiz {
                    let seg_cell = (cy as usize) * gw_usize + (cx.min(nx) as usize);
                    if (occ_grid[seg_cell] & 0b0001) != 0 {
                        step_cost += COST_ALONG_EDGE;
                    }
                    if (occ_grid[next_cell] & 0b1000) != 0 {
                        step_cost += COST_CROSS_EDGE;
                    }
                } else {
                    let seg_cell = (cy.min(ny) as usize) * gw_usize + (cx as usize);
                    if (occ_grid[seg_cell] & 0b0010) != 0 {
                        step_cost += COST_ALONG_EDGE;
                    }
                    if (occ_grid[next_cell] & 0b0100) != 0 {
                        step_cost += COST_CROSS_EDGE;
                    }
                }
                step_cost += cell_soft_cost[next_cell];
                if let Some(lca) = ctx.lca_rect {
                    if !lca.contains_point_inclusive(next_pt) {
                        step_cost += COST_LEAVE_LCA;
                    }
                }
                let seg = Segment::new(cur_pt, next_pt);
                for r in &ctx.container_outers {
                    if segment_runs_along_border(seg, *r) {
                        step_cost += COST_CONTAINER_BORDER_ALONG;
                    } else if segment_crosses_border(seg, *r) {
                        step_cost += COST_CONTAINER_BORDER_CROSS;
                    }
                }
            }

            let ng = g.saturating_add(step_cost);
            let next_idx = encode(nx, ny, ndir);
            if ng < best_g[next_idx] {
                best_g[next_idx] = ng;
                parent[next_idx] = cur_idx as u32;
                let nf = ng.saturating_add(heuristic(nx, ny));
                open.push(Reverse((nf, ng, ny, nx, ndir as u8)));
            }
        }
    }

    let Some(mut trace) = goal_state_idx else {
        return Ok(AStarResult {
            path: None,
            expanded,
        });
    };

    let mut rev_cells = Vec::new();
    let mut safety = 0usize;
    while trace != u32::MAX as usize && safety <= total_states {
        let cell_idx = trace / 4;
        let gx = (cell_idx % gw_usize) as i32;
        let gy = (cell_idx / gw_usize) as i32;
        rev_cells.push((gx, gy));
        if trace == start_idx {
            break;
        }
        trace = parent[trace] as usize;
        safety += 1;
    }
    rev_cells.reverse();

    Ok(AStarResult {
        path: Some(rev_cells),
        expanded,
    })
}

fn record_grid_occupancy(cells: &[(i32, i32)], gw: usize, occ_grid: &mut [u8]) {
    for win in cells.windows(2) {
        let (x0, y0) = win[0];
        let (x1, y1) = win[1];
        let idx0 = (y0 as usize) * gw + (x0 as usize);
        let idx1 = (y1 as usize) * gw + (x1 as usize);
        if y0 == y1 {
            let seg_idx = (y0 as usize) * gw + (x0.min(x1) as usize);
            if let Some(b) = occ_grid.get_mut(seg_idx) {
                *b |= 0b0001;
            }
            if let Some(b) = occ_grid.get_mut(idx0) {
                *b |= 0b0100;
            }
            if let Some(b) = occ_grid.get_mut(idx1) {
                *b |= 0b0100;
            }
        } else if x0 == x1 {
            let seg_idx = (y0.min(y1) as usize) * gw + (x0 as usize);
            if let Some(b) = occ_grid.get_mut(seg_idx) {
                *b |= 0b0010;
            }
            if let Some(b) = occ_grid.get_mut(idx0) {
                *b |= 0b1000;
            }
            if let Some(b) = occ_grid.get_mut(idx1) {
                *b |= 0b1000;
            }
        }
    }
}

fn build_self_loop(
    entity_id: &str,
    src: IntPoint,
    dst: IntPoint,
    offset: i32,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> Vec<IntPoint> {
    let bounds = if let Some(c) = containers.get(entity_id) {
        c.outer_rect
    } else if let Some(n) = nodes.get(entity_id) {
        n.body_rect
    } else {
        IntRect::new(src.x, src.y, 64, 64)
    };
    let top_y = bounds.y.saturating_sub(offset);
    let right_x = bounds.right().saturating_add(offset);
    simplify_orthogonal_polyline(vec![
        src,
        IntPoint::new(src.x, top_y),
        IntPoint::new(right_x, top_y),
        IntPoint::new(right_x, dst.y),
        dst,
    ])
}

fn build_controlled_fallback_route(
    src: IntPoint,
    src_side: PortSide,
    dst: IntPoint,
    dst_side: PortSide,
    clearance: i32,
    ctx: &EdgeObstacleContext,
    canvas: IntRect,
) -> Vec<IntPoint> {
    let (sdx, sdy) = GridDir::from_port_side(src_side).delta();
    let (ddx, ddy) = GridDir::from_port_side(dst_side).delta();
    let pad = clearance.max(16);
    let p1 = IntPoint::new(src.x + sdx * pad, src.y + sdy * pad);
    let p2 = IntPoint::new(dst.x + ddx * pad, dst.y + ddy * pad);

    // Try L-bend, Z-bend, and outer-perimeter detour candidates; pick first obstacle-free one.
    let mid_x = (p1.x + p2.x) / 2;
    let mid_y = (p1.y + p2.y) / 2;
    let candidates = [
        vec![
            src,
            p1,
            IntPoint::new(mid_x, p1.y),
            IntPoint::new(mid_x, p2.y),
            p2,
            dst,
        ],
        vec![
            src,
            p1,
            IntPoint::new(p1.x, mid_y),
            IntPoint::new(p2.x, mid_y),
            p2,
            dst,
        ],
        vec![
            src,
            p1,
            IntPoint::new(p1.x, canvas.y),
            IntPoint::new(p2.x, canvas.y),
            p2,
            dst,
        ],
        vec![
            src,
            p1,
            IntPoint::new(p1.x, canvas.bottom()),
            IntPoint::new(p2.x, canvas.bottom()),
            p2,
            dst,
        ],
    ];

    for cand in &candidates {
        let ortho = simplify_orthogonal_polyline(orthogonalize_waypoint_chain(cand));
        let clean = ortho.windows(2).all(|w| !ctx.segment_hits_hard(w[0], w[1]));
        if clean {
            return ortho;
        }
    }
    simplify_orthogonal_polyline(orthogonalize_waypoint_chain(&candidates[0]))
}

/// Inserts minimal orthogonal elbows between consecutive points that differ in both X and Y.
pub fn orthogonalize_waypoint_chain(points: &[IntPoint]) -> Vec<IntPoint> {
    if points.len() <= 1 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(points.len() * 2);
    out.push(points[0]);
    for &next in &points[1..] {
        if let Some(&prev) = out.last() {
            if prev.x != next.x && prev.y != next.y {
                out.push(IntPoint::new(next.x, prev.y));
            }
            if prev != next {
                out.push(next);
            }
        }
    }
    simplify_orthogonal_polyline(out)
}

fn polyline_intersects_unrelated_node(
    points: &[IntPoint],
    effective_from: &str,
    effective_to: &str,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> bool {
    for win in points.windows(2) {
        let seg = Segment::new(win[0], win[1]);
        for n in nodes.values() {
            if n.id == effective_from || n.id == effective_to {
                continue;
            }
            if seg.orthogonal_intersects_rect_interior(n.body_rect)
                || (!n.label_rect.is_empty()
                    && seg.orthogonal_intersects_rect_interior(n.label_rect))
            {
                return true;
            }
        }
    }
    false
}

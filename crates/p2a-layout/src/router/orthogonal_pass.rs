//! Shared port-to-grid stub snapping, A* assembly, and candidate route selection helpers
//! shared between `mod.rs` (primary A* pass) and `candidates.rs` (alternate side-pair pass).

use p2a_schema::layout::PortSide;

use crate::error::LayoutError;
use crate::geometry::{simplify_orthogonal_polyline, IntPoint};
use crate::limits::CancelGuard;

use super::astar::run_grid_astar;
use super::grid::{GridDir, GridSpec};
use super::obstacles::EdgeObstacleContext;
use super::occupancy::OccupancyGrid;
use super::orthogonalize::orthogonalize_waypoint_chain;
use super::scratch::AStarRequest;
use super::straight::{preferred_stub_push, snap_port_to_grid_stub};

pub(super) struct SnappedPortStubs {
    pub(super) start_stub: Vec<IntPoint>,
    pub(super) start_cell: (i32, i32),
    pub(super) end_stub: Vec<IntPoint>,
    pub(super) goal_cell: (i32, i32),
}

pub(super) fn snap_edge_pair_stubs(
    src_pt: IntPoint,
    src_side: PortSide,
    dst_pt: IntPoint,
    dst_side: PortSide,
    grid: GridSpec,
    ctx: &EdgeObstacleContext,
    clearance: i32,
) -> SnappedPortStubs {
    let min_push = clearance.max(grid.step);
    let src_push = preferred_stub_push(src_pt, dst_pt, src_side, dst_side, min_push);
    let dst_push = preferred_stub_push(dst_pt, src_pt, dst_side, src_side, min_push);
    let (start_stub, start_cell) =
        snap_port_to_grid_stub(src_pt, src_side, grid, ctx, clearance, src_push);
    let (end_stub, goal_cell) =
        snap_port_to_grid_stub(dst_pt, dst_side, grid, ctx, clearance, dst_push);
    SnappedPortStubs {
        start_stub,
        start_cell,
        end_stub,
        goal_cell,
    }
}

pub(super) fn assemble_stub_route(
    stubs: &SnappedPortStubs,
    grid: GridSpec,
    grid_cells: &[(i32, i32)],
) -> Vec<IntPoint> {
    let mut full_pts = stubs.start_stub.clone();
    for &(gx, gy) in grid_cells {
        full_pts.push(grid.cell_point(gx, gy));
    }
    for pt in stubs.end_stub.iter().rev() {
        full_pts.push(*pt);
    }
    simplify_orthogonal_polyline(orthogonalize_waypoint_chain(&full_pts))
}

pub(super) struct PortAStarParams<'a> {
    pub(super) stubs: &'a SnappedPortStubs,
    pub(super) src_side: PortSide,
    pub(super) dst_side: PortSide,
    pub(super) grid: GridSpec,
    pub(super) ctx: &'a EdgeObstacleContext,
    pub(super) occ: &'a OccupancyGrid,
    pub(super) use_soft_penalties: bool,
    pub(super) max_expansions: usize,
    pub(super) cancel: &'a CancelGuard<'a>,
}

pub(super) struct PortAStarRun {
    pub(super) path: Option<Vec<(i32, i32)>>,
    pub(super) expanded: usize,
    pub(super) cleaned_points: Option<Vec<IntPoint>>,
}

pub(super) fn run_port_astar_between(
    params: &PortAStarParams<'_>,
) -> Result<PortAStarRun, LayoutError> {
    let res = run_grid_astar(&AStarRequest {
        start: params.stubs.start_cell,
        goal: params.stubs.goal_cell,
        start_dir: GridDir::from_port_side(params.src_side),
        goal_entry_dir: GridDir::from_port_side(params.dst_side).opposite(),
        grid: params.grid,
        ctx: params.ctx,
        occ: params.occ,
        use_soft_penalties: params.use_soft_penalties,
        max_expansions: params.max_expansions,
        cancel: params.cancel,
    })?;
    let cleaned_points = res
        .path
        .as_ref()
        .map(|grid_cells| assemble_stub_route(params.stubs, params.grid, grid_cells));
    Ok(PortAStarRun {
        path: res.path,
        expanded: res.expanded,
        cleaned_points,
    })
}

//! Deterministic adaptive-grid A* search for orthogonal edge routing.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::error::LayoutError;
use crate::geometry::{IntPoint, IntRect, Segment};
use crate::limits::CancelGuard;

use super::obstacles::{segment_crosses_border, segment_runs_along_border, EdgeObstacleContext};
use super::occupancy::OccupancyGrid;
use super::{GridDir, GridSpec};

const COST_STEP: i32 = 1;
const COST_BEND: i32 = 12;
const COST_CROSS_EDGE: i32 = 10;
const COST_ALONG_EDGE: i32 = 40;
const COST_NEAR_OBSTACLE: i32 = 3;
const COST_CONTAINER_HEADER: i32 = 50;
const COST_CONTAINER_BORDER_ALONG: i32 = 20;
const COST_CONTAINER_BORDER_CROSS: i32 = 4;
const COST_LEAVE_LCA: i32 = 6;
const COST_UNRELATED_CONTAINER_INTERIOR: i32 = 24;
const COST_UNRELATED_CONTAINER_BACKWARD_INTERIOR: i32 = 40;

pub(super) struct AStarRequest<'a> {
    pub start: (i32, i32),
    pub goal: (i32, i32),
    pub start_dir: GridDir,
    pub goal_entry_dir: GridDir,
    pub grid: GridSpec,
    pub ctx: &'a EdgeObstacleContext,
    pub occ: &'a OccupancyGrid,
    pub use_soft_penalties: bool,
    pub max_expansions: usize,
    pub cancel: &'a CancelGuard<'a>,
}

pub(super) struct AStarResult {
    pub path: Option<Vec<(i32, i32)>>,
    pub expanded: usize,
}

pub(super) fn run_grid_astar(req: &AStarRequest<'_>) -> Result<AStarResult, LayoutError> {
    if req.start == req.goal {
        return Ok(AStarResult {
            path: Some(vec![req.start]),
            expanded: 0,
        });
    }

    let gw_usize = req.grid.w as usize;
    let num_cells = req.grid.cell_count();
    let blocked_cell = build_blocked_bitmap(req.grid, &req.ctx.hard_rects);
    let cell_soft_cost = build_soft_cost_map(req.grid, req.ctx, req.use_soft_penalties);

    // State index: ((gy * gw + gx) * 4 + dir)
    let total_states = num_cells.saturating_mul(4);
    let mut best_g: Vec<i32> = vec![i32::MAX; total_states];
    let mut parent: Vec<u32> = vec![u32::MAX; total_states];

    let encode = |x: i32, y: i32, d: GridDir| -> usize {
        (((y as usize) * gw_usize + (x as usize)) * 4) + (d as usize)
    };
    let heuristic = |x: i32, y: i32, dir: GridDir| -> i32 {
        let dx = req.goal.0 - x;
        let dy = req.goal.1 - y;
        let manhattan = (dx.abs() + dy.abs()).saturating_mul(COST_STEP);
        if dx == 0 && dy == 0 {
            return 0;
        }
        let (ddx, ddy) = dir.delta();
        let aligned_straight = (dx == 0 && dy * ddy > 0) || (dy == 0 && dx * ddx > 0);
        let min_bends = if aligned_straight {
            0
        } else if dx * ddx <= 0 && dy * ddy <= 0 {
            2
        } else {
            1
        };
        manhattan.saturating_add(min_bends * COST_BEND)
    };

    // Priority queue: Reverse((f, g, gy, gx, dir_idx)) -> 100% deterministic tie-breaking!
    type OpenEntry = Reverse<(i32, i32, i32, i32, u8)>;
    let mut open: BinaryHeap<OpenEntry> = BinaryHeap::new();
    let start_idx = encode(req.start.0, req.start.1, req.start_dir);
    best_g[start_idx] = 0;
    open.push(Reverse((
        heuristic(req.start.0, req.start.1, req.start_dir),
        0,
        req.start.1,
        req.start.0,
        req.start_dir as u8,
    )));

    let mut expanded = 0usize;
    let mut goal_state_idx: Option<usize> = None;

    while let Some(Reverse((_f, g, cy, cx, d_u8))) = open.pop() {
        if expanded.is_multiple_of(256) {
            req.cancel.check()?;
        }
        let dir = GridDir::ALL[d_u8 as usize];
        let cur_idx = encode(cx, cy, dir);
        if g > best_g[cur_idx] {
            continue;
        }
        if (cx, cy) == req.goal {
            goal_state_idx = Some(cur_idx);
            break;
        }
        expanded += 1;
        if expanded > req.max_expansions {
            break;
        }

        let cur_pt = req.grid.cell_point(cx, cy);
        for ndir in GridDir::ALL {
            if ndir == dir.opposite() {
                continue;
            }
            let (ddx, ddy) = ndir.delta();
            let (nx, ny) = (cx + ddx, cy + ddy);
            if nx < 0 || ny < 0 || nx >= req.grid.w || ny >= req.grid.h {
                continue;
            }
            let next_cell = (ny as usize) * gw_usize + (nx as usize);
            if (nx, ny) != req.goal && blocked_cell[next_cell] {
                continue;
            }
            let next_pt = req.grid.cell_point(nx, ny);
            if req.ctx.segment_hits_hard(cur_pt, next_pt) {
                continue;
            }

            let step = StepTransition {
                cur: (cx, cy),
                next: (nx, ny),
                cur_pt,
                next_pt,
                dir,
                ndir,
                next_cell,
            };
            let step_cost = compute_step_cost(req, &step, &cell_soft_cost);
            let ng = g.saturating_add(step_cost);
            let next_idx = encode(nx, ny, ndir);
            if ng < best_g[next_idx] {
                best_g[next_idx] = ng;
                parent[next_idx] = cur_idx as u32;
                let nf = ng.saturating_add(heuristic(nx, ny, ndir));
                open.push(Reverse((nf, ng, ny, nx, ndir as u8)));
            }
        }
    }

    let path = goal_state_idx
        .map(|goal_idx| reconstruct_path(goal_idx, start_idx, gw_usize, total_states, &parent));
    Ok(AStarResult { path, expanded })
}

struct StepTransition {
    cur: (i32, i32),
    next: (i32, i32),
    cur_pt: IntPoint,
    next_pt: IntPoint,
    dir: GridDir,
    ndir: GridDir,
    next_cell: usize,
}

fn compute_step_cost(req: &AStarRequest<'_>, step: &StepTransition, cell_soft_cost: &[i32]) -> i32 {
    let mut step_cost = COST_STEP;
    if step.ndir != step.dir {
        step_cost += COST_BEND;
    }
    if step.next == req.goal && step.ndir != req.goal_entry_dir {
        step_cost += COST_BEND / 2;
    }

    if req.use_soft_penalties {
        step_cost += req.occ.step_penalty(
            step.cur,
            step.next,
            step.ndir,
            COST_ALONG_EDGE,
            COST_CROSS_EDGE,
        );
        step_cost += cell_soft_cost[step.next_cell];
        if let Some(lca) = req.ctx.lca_rect {
            if !lca.contains_point_inclusive(step.next_pt) {
                step_cost += COST_LEAVE_LCA;
            }
        }
        let seg = Segment::new(step.cur_pt, step.next_pt);
        for r in &req.ctx.container_outers {
            if segment_runs_along_border(seg, *r) {
                step_cost += COST_CONTAINER_BORDER_ALONG;
            } else if segment_crosses_border(seg, *r) {
                step_cost += COST_CONTAINER_BORDER_CROSS;
            }
        }
    }
    step_cost
}

fn build_blocked_bitmap(grid: GridSpec, hard_rects: &[IntRect]) -> Vec<bool> {
    let mut blocked = vec![false; grid.cell_count()];
    mark_rect_cells(grid, hard_rects, false, &mut blocked);
    blocked
}

fn build_soft_cost_map(
    grid: GridSpec,
    ctx: &EdgeObstacleContext,
    use_soft_penalties: bool,
) -> Vec<i32> {
    let num_cells = grid.cell_count();
    let mut cell_soft_cost = vec![0i32; num_cells];
    if !use_soft_penalties {
        return cell_soft_cost;
    }
    let mut near_mark = vec![false; num_cells];
    mark_rect_cells(grid, &ctx.near_rects, true, &mut near_mark);
    let mut header_mark = vec![false; num_cells];
    mark_rect_cells(grid, &ctx.header_rects, false, &mut header_mark);
    let interior_penalty = if ctx.is_long_reverse_flow {
        COST_UNRELATED_CONTAINER_BACKWARD_INTERIOR
    } else if ctx.is_reverse_flow {
        COST_UNRELATED_CONTAINER_INTERIOR
    } else {
        0
    };
    let unrelated_mark = if interior_penalty > 0 && !ctx.unrelated_container_rects.is_empty() {
        let mut mark = vec![false; num_cells];
        mark_rect_cells(grid, &ctx.unrelated_container_rects, false, &mut mark);
        mark
    } else {
        Vec::new()
    };

    for idx in 0..num_cells {
        let mut c = 0i32;
        if near_mark[idx] {
            c += COST_NEAR_OBSTACLE;
        }
        if header_mark[idx] {
            c += COST_CONTAINER_HEADER;
        }
        if unrelated_mark.get(idx).copied().unwrap_or(false) {
            c += interior_penalty;
        }
        cell_soft_cost[idx] = c;
    }
    cell_soft_cost
}

fn mark_rect_cells(grid: GridSpec, rects: &[IntRect], inclusive: bool, mark: &mut [bool]) {
    let gw_usize = grid.w as usize;
    for r in rects {
        let gx0 = ((r.x - grid.ox) / grid.step).max(0).min(grid.w - 1);
        let gx1 = ((r.right() - grid.ox) / grid.step + 1)
            .max(0)
            .min(grid.w - 1);
        let gy0 = ((r.y - grid.oy) / grid.step).max(0).min(grid.h - 1);
        let gy1 = ((r.bottom() - grid.oy) / grid.step + 1)
            .max(0)
            .min(grid.h - 1);
        for gy in gy0..=gy1 {
            let py = grid.oy + gy * grid.step;
            let y_out = if inclusive {
                py < r.y || py > r.bottom()
            } else {
                py <= r.y || py >= r.bottom()
            };
            if y_out {
                continue;
            }
            let row_base = (gy as usize) * gw_usize;
            for gx in gx0..=gx1 {
                let px = grid.ox + gx * grid.step;
                let x_in = if inclusive {
                    px >= r.x && px <= r.right()
                } else {
                    px > r.x && px < r.right()
                };
                if x_in {
                    mark[row_base + (gx as usize)] = true;
                }
            }
        }
    }
}

fn reconstruct_path(
    goal_state_idx: usize,
    start_idx: usize,
    gw_usize: usize,
    total_states: usize,
    parent: &[u32],
) -> Vec<(i32, i32)> {
    let mut trace = goal_state_idx;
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
    rev_cells
}

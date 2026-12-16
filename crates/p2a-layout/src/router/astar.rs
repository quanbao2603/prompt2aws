//! Deterministic adaptive-grid A* search for orthogonal edge routing.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::error::LayoutError;
use crate::geometry::{IntRect, Segment};
use crate::limits::CancelGuard;

use super::obstacles::{
    segment_crosses_border, segment_runs_along_border, EdgeObstacleContext, PrecomputedGridMasks,
};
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

type OpenEntry = Reverse<(i32, i32, i32, i32, u8)>;

#[derive(Default)]
pub(super) struct AStarScratch {
    generation: u32,
    best_g: Vec<i32>,
    best_g_gen: Vec<u32>,
    parent: Vec<u32>,
    open: BinaryHeap<OpenEntry>,
    cell_soft_cost: Vec<i32>,
    soft_cost_gen: Vec<u32>,
    near_mark_gen: Vec<u32>,
    header_mark_gen: Vec<u32>,
    unrelated_mark_gen: Vec<u32>,
}

impl AStarScratch {
    fn begin_run(&mut self, num_cells: usize, total_states: usize) -> u32 {
        if self.best_g.len() < total_states {
            self.best_g.resize(total_states, i32::MAX);
            self.best_g_gen.resize(total_states, 0);
            self.parent.resize(total_states, u32::MAX);
        }
        if self.cell_soft_cost.len() < num_cells {
            self.cell_soft_cost.resize(num_cells, 0);
            self.soft_cost_gen.resize(num_cells, 0);
            self.near_mark_gen.resize(num_cells, 0);
            self.header_mark_gen.resize(num_cells, 0);
            self.unrelated_mark_gen.resize(num_cells, 0);
        }
        self.open.clear();
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.best_g_gen.fill(0);
            self.soft_cost_gen.fill(0);
            self.near_mark_gen.fill(0);
            self.header_mark_gen.fill(0);
            self.unrelated_mark_gen.fill(0);
            self.generation = 1;
        }
        self.generation
    }
}

thread_local! {
    static ASTAR_SCRATCH: RefCell<AStarScratch> = RefCell::new(AStarScratch::default());
}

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
    ASTAR_SCRATCH.with(|cell| match cell.try_borrow_mut() {
        Ok(mut scratch) => run_grid_astar_with_scratch(req, &mut scratch),
        Err(_) => run_grid_astar_with_scratch(req, &mut AStarScratch::default()),
    })
}

fn run_grid_astar_with_scratch(
    req: &AStarRequest<'_>,
    scratch: &mut AStarScratch,
) -> Result<AStarResult, LayoutError> {
    let gw_usize = req.grid.w as usize;
    let num_cells = req.grid.cell_count();
    let total_states = num_cells.saturating_mul(4);
    let gen_id = scratch.begin_run(num_cells, total_states);
    let masks = req.ctx.precomputed_masks(req.grid);

    if req.use_soft_penalties {
        populate_soft_cost_map(req.grid, req.ctx, gen_id, scratch);
    }

    let encode = |x: i32, y: i32, d: GridDir| -> usize {
        (((y as usize) * gw_usize + (x as usize)) * 4) + (d as usize)
    };
    let heuristic = |x: i32, y: i32, dir: GridDir| -> i32 {
        let (dx, dy) = (req.goal.0 - x, req.goal.1 - y);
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

    let start_idx = encode(req.start.0, req.start.1, req.start_dir);
    scratch.best_g[start_idx] = 0;
    scratch.best_g_gen[start_idx] = gen_id;
    scratch.parent[start_idx] = u32::MAX;
    scratch.open.push(Reverse((
        heuristic(req.start.0, req.start.1, req.start_dir),
        0,
        req.start.1,
        req.start.0,
        req.start_dir as u8,
    )));

    let mut expanded = 0usize;
    let mut goal_state_idx: Option<usize> = None;

    while let Some(Reverse((_f, g, cy, cx, d_u8))) = scratch.open.pop() {
        if expanded.is_multiple_of(256) {
            req.cancel.check()?;
        }
        let dir = GridDir::ALL[d_u8 as usize];
        let cur_idx = encode(cx, cy, dir);
        if scratch.best_g_gen[cur_idx] == gen_id && g > scratch.best_g[cur_idx] {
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
            let (cell_blocked, edge_blocked, border_mask) =
                lookup_step_masks(masks, req, (cx, cy), (nx, ny), ndir, next_cell);
            if edge_blocked || ((nx, ny) != req.goal && cell_blocked) {
                continue;
            }

            let step = StepTransition {
                cur: (cx, cy),
                next: (nx, ny),
                dir,
                ndir,
                next_cell,
                border_mask,
            };
            let step_cost = compute_step_cost(req, &step, gen_id, scratch);
            let ng = g.saturating_add(step_cost);
            let next_idx = encode(nx, ny, ndir);
            let prev_g = if scratch.best_g_gen[next_idx] == gen_id {
                scratch.best_g[next_idx]
            } else {
                i32::MAX
            };
            if ng < prev_g {
                scratch.best_g[next_idx] = ng;
                scratch.best_g_gen[next_idx] = gen_id;
                scratch.parent[next_idx] = cur_idx as u32;
                let nf = ng.saturating_add(heuristic(nx, ny, ndir));
                scratch.open.push(Reverse((nf, ng, ny, nx, ndir as u8)));
            }
        }
    }

    let path = goal_state_idx
        .map(|g| reconstruct_path(g, start_idx, gw_usize, total_states, &scratch.parent));
    Ok(AStarResult { path, expanded })
}

#[inline]
fn lookup_step_masks(
    masks: Option<&PrecomputedGridMasks>,
    req: &AStarRequest<'_>,
    cur: (i32, i32),
    next: (i32, i32),
    ndir: GridDir,
    next_cell: usize,
) -> (bool, bool, Option<u32>) {
    if let Some(m) = masks {
        let gw = req.grid.w as usize;
        let cell_blocked = m.blocked_cell[next_cell] != 0;
        let (edge_blocked, border_mask) = match ndir {
            GridDir::East => {
                let idx = (cur.1 as usize) * (gw - 1) + (cur.0 as usize);
                (m.blocked_edge_h[idx] != 0, m.border_mask_h[idx])
            }
            GridDir::West => {
                let idx = (cur.1 as usize) * (gw - 1) + (next.0 as usize);
                (m.blocked_edge_h[idx] != 0, m.border_mask_h[idx])
            }
            GridDir::South => {
                let idx = (cur.1 as usize) * gw + (cur.0 as usize);
                (m.blocked_edge_v[idx] != 0, m.border_mask_v[idx])
            }
            GridDir::North => {
                let idx = (next.1 as usize) * gw + (cur.0 as usize);
                (m.blocked_edge_v[idx] != 0, m.border_mask_v[idx])
            }
        };
        (cell_blocked, edge_blocked, Some(border_mask))
    } else {
        let cur_pt = req.grid.cell_point(cur.0, cur.1);
        let next_pt = req.grid.cell_point(next.0, next.1);
        (
            req.ctx.point_inside_hard(next_pt),
            req.ctx.segment_hits_hard(cur_pt, next_pt),
            None,
        )
    }
}

struct StepTransition {
    cur: (i32, i32),
    next: (i32, i32),
    dir: GridDir,
    ndir: GridDir,
    next_cell: usize,
    border_mask: Option<u32>,
}

fn compute_step_cost(
    req: &AStarRequest<'_>,
    step: &StepTransition,
    gen_id: u32,
    scratch: &AStarScratch,
) -> i32 {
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
        if scratch.soft_cost_gen[step.next_cell] == gen_id {
            step_cost += scratch.cell_soft_cost[step.next_cell];
        }
        if let Some(lca) = req.ctx.lca_rect {
            let next_pt = req.grid.cell_point(step.next.0, step.next.1);
            if !lca.contains_point_inclusive(next_pt) {
                step_cost += COST_LEAVE_LCA;
            }
        }
        if let Some(mask) = step.border_mask {
            let along = (mask >> 16) as i32;
            let cross = (mask & 0xFFFF) as i32;
            step_cost += along * COST_CONTAINER_BORDER_ALONG + cross * COST_CONTAINER_BORDER_CROSS;
        } else {
            let seg = Segment::new(
                req.grid.cell_point(step.cur.0, step.cur.1),
                req.grid.cell_point(step.next.0, step.next.1),
            );
            for r in &req.ctx.container_outers {
                if segment_runs_along_border(seg, *r) {
                    step_cost += COST_CONTAINER_BORDER_ALONG;
                } else if segment_crosses_border(seg, *r) {
                    step_cost += COST_CONTAINER_BORDER_CROSS;
                }
            }
        }
    }
    step_cost
}

#[derive(Clone, Copy)]
enum SoftCostChannel {
    Near,
    Header,
    Unrelated,
}

struct RectCostStamp<'a> {
    rects: &'a [IntRect],
    inclusive: bool,
    cost: i32,
    channel: SoftCostChannel,
}

fn populate_soft_cost_map(
    grid: GridSpec,
    ctx: &EdgeObstacleContext,
    gen_id: u32,
    s: &mut AStarScratch,
) {
    let interior_penalty = if ctx.is_long_reverse_flow {
        COST_UNRELATED_CONTAINER_BACKWARD_INTERIOR
    } else if ctx.is_reverse_flow {
        COST_UNRELATED_CONTAINER_INTERIOR
    } else {
        0
    };
    let passes = [
        RectCostStamp {
            rects: &ctx.near_rects,
            inclusive: true,
            cost: COST_NEAR_OBSTACLE,
            channel: SoftCostChannel::Near,
        },
        RectCostStamp {
            rects: &ctx.header_rects,
            inclusive: false,
            cost: COST_CONTAINER_HEADER,
            channel: SoftCostChannel::Header,
        },
        RectCostStamp {
            rects: &ctx.unrelated_container_rects,
            inclusive: false,
            cost: interior_penalty,
            channel: SoftCostChannel::Unrelated,
        },
    ];
    for pass in passes {
        if pass.cost > 0 && !pass.rects.is_empty() {
            stamp_rect_cost(grid, gen_id, &pass, s);
        }
    }
}

fn stamp_rect_cost(grid: GridSpec, gen_id: u32, stamp: &RectCostStamp<'_>, s: &mut AStarScratch) {
    let seen_gen = match stamp.channel {
        SoftCostChannel::Near => &mut s.near_mark_gen,
        SoftCostChannel::Header => &mut s.header_mark_gen,
        SoftCostChannel::Unrelated => &mut s.unrelated_mark_gen,
    };
    let (soft_gen, cell_soft) = (&mut s.soft_cost_gen, &mut s.cell_soft_cost);
    let gw = grid.w as usize;
    for r in stamp.rects {
        let gx0 = ((r.x - grid.ox) / grid.step).clamp(0, grid.w - 1);
        let gx1 = ((r.right() - grid.ox) / grid.step + 1).clamp(0, grid.w - 1);
        let gy0 = ((r.y - grid.oy) / grid.step).clamp(0, grid.h - 1);
        let gy1 = ((r.bottom() - grid.oy) / grid.step + 1).clamp(0, grid.h - 1);
        let (y_min, y_max, x_min, x_max) = if stamp.inclusive {
            (r.y, r.bottom(), r.x, r.right())
        } else {
            (r.y + 1, r.bottom() - 1, r.x + 1, r.right() - 1)
        };
        for gy in gy0..=gy1 {
            let py = grid.oy + gy * grid.step;
            if py < y_min || py > y_max {
                continue;
            }
            let row_base = (gy as usize) * gw;
            for gx in gx0..=gx1 {
                let px = grid.ox + gx * grid.step;
                if px < x_min || px > x_max {
                    continue;
                }
                let idx = row_base + (gx as usize);
                if seen_gen[idx] != gen_id {
                    seen_gen[idx] = gen_id;
                    let base = if soft_gen[idx] == gen_id {
                        cell_soft[idx]
                    } else {
                        0
                    };
                    soft_gen[idx] = gen_id;
                    cell_soft[idx] = base + stamp.cost;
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

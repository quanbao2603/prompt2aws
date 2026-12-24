//! A* search cost constants, soft penalty map stamping, and step-cost computation.

use crate::geometry::Segment;

use super::grid::GridDir;
use super::grid::GridSpec;
use super::obstacles::EdgeObstacleContext;
use super::scratch::{AStarRequest, AStarScratch};

pub(super) const COST_STEP: i32 = 1;
pub(super) const COST_BEND: i32 = 12;
pub(super) const COST_CROSS_EDGE: i32 = 10;
pub(super) const COST_ALONG_EDGE: i32 = 40;
const COST_CONTAINER_BORDER_ALONG: i32 = 20;
const COST_CONTAINER_BORDER_CROSS: i32 = 4;
const COST_LEAVE_LCA: i32 = 6;

pub(super) struct StepTransition {
    pub(super) cur: (i32, i32),
    pub(super) next: (i32, i32),
    pub(super) dir: GridDir,
    pub(super) ndir: GridDir,
    pub(super) next_cell: usize,
    pub(super) border_mask: Option<u32>,
}

pub(super) fn compute_step_cost(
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
        step_cost += scratch.soft_cost_at(step.next_cell, gen_id);
        let next_pt = req.grid.cell_point(step.next.0, step.next.1);
        if req.ctx.leaves_lca(next_pt) {
            step_cost += COST_LEAVE_LCA;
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
            step_cost += req.ctx.border_penalty_for_segment(
                seg,
                COST_CONTAINER_BORDER_ALONG,
                COST_CONTAINER_BORDER_CROSS,
            );
        }
    }
    step_cost
}

pub(super) fn populate_soft_cost_map(
    grid: GridSpec,
    ctx: &EdgeObstacleContext,
    gen_id: u32,
    s: &mut AStarScratch,
) {
    s.stamp_soft_cost_zones(grid, ctx, gen_id);
}

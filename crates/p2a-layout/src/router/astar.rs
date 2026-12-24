//! Deterministic adaptive-grid A* search for orthogonal edge routing.

use std::cell::RefCell;

use crate::error::LayoutError;

use super::cost_model::{
    compute_step_cost, populate_soft_cost_map, StepTransition, COST_BEND, COST_STEP,
};
use super::grid::GridDir;
use super::scratch::{AStarRequest, AStarResult, AStarScratch, RelaxCandidate};

thread_local! {
    static ASTAR_SCRATCH: RefCell<AStarScratch> = RefCell::new(AStarScratch::default());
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
    let gen_id = scratch.begin_run(req.grid, req.ctx, num_cells, total_states);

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
    let start_h = heuristic(req.start.0, req.start.1, req.start_dir);
    scratch.push_start(
        start_idx,
        gen_id,
        start_h,
        req.start.1,
        req.start.0,
        req.start_dir,
    );

    let mut expanded = 0usize;
    let mut goal_state_idx: Option<usize> = None;

    while let Some((_f, g, cy, cx, d_u8)) = scratch.pop_open() {
        if expanded.is_multiple_of(256) {
            req.cancel.check()?;
        }
        let dir = GridDir::ALL[d_u8 as usize];
        let cur_idx = encode(cx, cy, dir);
        if scratch.is_stale(cur_idx, gen_id, g) {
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
            let (cell_blocked, edge_blocked, border_mask) = lookup_step_masks(
                scratch.step_masks((cx, cy), (nx, ny), ndir, next_cell),
                req,
                (cx, cy),
                (nx, ny),
            );
            if edge_blocked
                || ((nx, ny) != req.goal && cell_blocked)
                || ((nx, ny) == req.goal
                    && req.use_soft_penalties
                    && ndir == req.goal_entry_dir.opposite())
            {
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
            let nf = ng.saturating_add(heuristic(nx, ny, ndir));
            scratch.relax(RelaxCandidate {
                next_idx,
                cur_idx,
                gen_id,
                ng,
                nf,
                ny,
                nx,
                ndir,
            });
        }
    }

    let path =
        goal_state_idx.map(|g| scratch.reconstruct_path(g, start_idx, gw_usize, total_states));
    Ok(AStarResult { path, expanded })
}

#[inline]
fn lookup_step_masks(
    masks: Option<(bool, bool, u32)>,
    req: &AStarRequest<'_>,
    cur: (i32, i32),
    next: (i32, i32),
) -> (bool, bool, Option<u32>) {
    if let Some((cell_blocked, edge_blocked, border_mask)) = masks {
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

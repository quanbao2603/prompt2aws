//! A* search scratch buffers, soft-cost map stamping, and path reconstruction.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::limits::CancelGuard;

use super::grid::{GridDir, GridSpec};
use super::obstacle_masks::PrecomputedGridMasks;
use super::obstacles::EdgeObstacleContext;
use super::occupancy::OccupancyGrid;

type OpenEntry = Reverse<(i32, i32, i32, i32, u8)>;

const COST_NEAR_OBSTACLE: i32 = 3;
const COST_CONTAINER_HEADER: i32 = 50;

pub(super) struct RelaxCandidate {
    pub next_idx: usize,
    pub cur_idx: usize,
    pub gen_id: u32,
    pub ng: i32,
    pub nf: i32,
    pub ny: i32,
    pub nx: i32,
    pub ndir: GridDir,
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
    precomputed_masks: Option<(u64, GridSpec, PrecomputedGridMasks)>,
}

impl AStarScratch {
    pub(super) fn begin_run(
        &mut self,
        grid: GridSpec,
        ctx: &EdgeObstacleContext,
        num_cells: usize,
        total_states: usize,
    ) -> u32 {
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
        let need_rebuild = match &self.precomputed_masks {
            Some((cid, _, masks)) => *cid != ctx.context_id() || !masks.matches_grid(grid),
            None => true,
        };
        if need_rebuild {
            let built = PrecomputedGridMasks::build(grid, ctx);
            self.precomputed_masks = Some((ctx.context_id(), grid, built));
        }
        self.generation
    }

    pub(super) fn step_masks(
        &self,
        cur: (i32, i32),
        next: (i32, i32),
        ndir: GridDir,
        next_cell: usize,
    ) -> Option<(bool, bool, u32)> {
        self.precomputed_masks
            .as_ref()
            .map(|(_, _, m)| m.step_masks(cur, next, ndir, next_cell))
    }

    pub(super) fn stamp_soft_cost_zones(
        &mut self,
        grid: GridSpec,
        ctx: &EdgeObstacleContext,
        gen_id: u32,
    ) {
        ctx.stamp_soft_cost_grid(
            grid,
            COST_NEAR_OBSTACLE,
            COST_CONTAINER_HEADER,
            |channel, idx, cost| {
                self.mark_soft_cell(channel, idx, gen_id, cost);
            },
        );
    }

    fn mark_soft_cell(&mut self, channel: u8, idx: usize, gen_id: u32, cost: i32) {
        let seen_gen = match channel {
            0 => &mut self.near_mark_gen,
            1 => &mut self.header_mark_gen,
            _ => &mut self.unrelated_mark_gen,
        };
        if seen_gen[idx] != gen_id {
            seen_gen[idx] = gen_id;
            let base = if self.soft_cost_gen[idx] == gen_id {
                self.cell_soft_cost[idx]
            } else {
                0
            };
            self.soft_cost_gen[idx] = gen_id;
            self.cell_soft_cost[idx] = base + cost;
        }
    }

    pub(super) fn soft_cost_at(&self, next_cell: usize, gen_id: u32) -> i32 {
        if self.soft_cost_gen[next_cell] == gen_id {
            self.cell_soft_cost[next_cell]
        } else {
            0
        }
    }

    pub(super) fn push_start(
        &mut self,
        start_idx: usize,
        gen_id: u32,
        f: i32,
        y: i32,
        x: i32,
        dir: GridDir,
    ) {
        self.best_g[start_idx] = 0;
        self.best_g_gen[start_idx] = gen_id;
        self.parent[start_idx] = u32::MAX;
        self.open.push(Reverse((f, 0, y, x, dir as u8)));
    }

    pub(super) fn pop_open(&mut self) -> Option<(i32, i32, i32, i32, u8)> {
        self.open
            .pop()
            .map(|Reverse((f, g, y, x, d))| (f, g, y, x, d))
    }

    pub(super) fn is_stale(&self, idx: usize, gen_id: u32, g: i32) -> bool {
        self.best_g_gen[idx] == gen_id && g > self.best_g[idx]
    }

    pub(super) fn relax(&mut self, cand: RelaxCandidate) -> bool {
        let prev_g = if self.best_g_gen[cand.next_idx] == cand.gen_id {
            self.best_g[cand.next_idx]
        } else {
            i32::MAX
        };
        if cand.ng < prev_g {
            self.best_g[cand.next_idx] = cand.ng;
            self.best_g_gen[cand.next_idx] = cand.gen_id;
            self.parent[cand.next_idx] = cand.cur_idx as u32;
            self.open.push(Reverse((
                cand.nf,
                cand.ng,
                cand.ny,
                cand.nx,
                cand.ndir as u8,
            )));
            true
        } else {
            false
        }
    }

    pub(super) fn reconstruct_path(
        &self,
        goal_state_idx: usize,
        start_idx: usize,
        gw_usize: usize,
        total_states: usize,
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
            trace = self.parent[trace] as usize;
            safety += 1;
        }
        rev_cells.reverse();
        rev_cells
    }
}

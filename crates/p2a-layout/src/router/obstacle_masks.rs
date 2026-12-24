//! Precomputed hard/inclusive/border obstacle grid masks (`PrecomputedGridMasks`).

use crate::geometry::IntRect;

use super::grid::{GridDir, GridSpec};
use super::obstacles::EdgeObstacleContext;

pub(crate) struct PrecomputedGridMasks {
    grid: GridSpec,
    blocked_cell: Vec<u8>,
    blocked_edge_h: Vec<u8>,
    blocked_edge_v: Vec<u8>,
    /// Packed `(along_count << 16) | cross_count` for each horizontal/vertical grid step.
    border_mask_h: Vec<u32>,
    border_mask_v: Vec<u32>,
}

impl PrecomputedGridMasks {
    pub(super) fn matches_grid(&self, grid: GridSpec) -> bool {
        self.grid.step == grid.step
            && self.grid.ox == grid.ox
            && self.grid.oy == grid.oy
            && self.grid.w == grid.w
            && self.grid.h == grid.h
    }

    pub(super) fn build(grid: GridSpec, ctx: &EdgeObstacleContext) -> Self {
        let (gw, gh) = (grid.w.max(0) as usize, grid.h.max(0) as usize);
        let h_edges = gw.saturating_sub(1).saturating_mul(gh);
        let v_edges = gw.saturating_mul(gh.saturating_sub(1));
        let mut masks = Self {
            grid,
            blocked_cell: vec![0u8; gw.saturating_mul(gh)],
            blocked_edge_h: vec![0u8; h_edges],
            blocked_edge_v: vec![0u8; v_edges],
            border_mask_h: vec![0u32; h_edges],
            border_mask_v: vec![0u32; v_edges],
        };
        ctx.visit_mask_rects(|inclusive, r| {
            if !r.is_empty() {
                masks.mark_rect_cells_and_edges(r, inclusive);
            }
        });
        ctx.visit_container_outer_rects(|r| {
            masks.mark_border_masks(r);
        });
        masks
    }

    /// Returns `(cell_blocked, edge_blocked, border_mask)` for one grid step.
    pub(super) fn step_masks(
        &self,
        cur: (i32, i32),
        next: (i32, i32),
        ndir: GridDir,
        next_cell: usize,
    ) -> (bool, bool, u32) {
        let gw = self.grid.w as usize;
        let cell_blocked = self.blocked_cell[next_cell] != 0;
        let (edge_blocked, border_mask) = match ndir {
            GridDir::East => {
                let idx = (cur.1 as usize) * (gw - 1) + (cur.0 as usize);
                (self.blocked_edge_h[idx] != 0, self.border_mask_h[idx])
            }
            GridDir::West => {
                let idx = (cur.1 as usize) * (gw - 1) + (next.0 as usize);
                (self.blocked_edge_h[idx] != 0, self.border_mask_h[idx])
            }
            GridDir::South => {
                let idx = (cur.1 as usize) * gw + (cur.0 as usize);
                (self.blocked_edge_v[idx] != 0, self.border_mask_v[idx])
            }
            GridDir::North => {
                let idx = (next.1 as usize) * gw + (cur.0 as usize);
                (self.blocked_edge_v[idx] != 0, self.border_mask_v[idx])
            }
        };
        (cell_blocked, edge_blocked, border_mask)
    }

    fn mark_rect_cells_and_edges(&mut self, r: IntRect, inclusive: bool) {
        let grid = self.grid;
        let gw = grid.w as usize;
        let (gx0, gx1) = grid_span(r.x, r.right(), grid.ox, grid.step, grid.w - 1);
        let (gy0, gy1) = grid_span(r.y, r.bottom(), grid.oy, grid.step, grid.h - 1);
        let (hx0, hx1) = grid_span(r.x, r.right(), grid.ox, grid.step, grid.w - 2);
        for gy in gy0..=gy1 {
            let py = grid.oy + gy * grid.step;
            let y_ok = if inclusive {
                py >= r.y && py <= r.bottom()
            } else {
                py > r.y && py < r.bottom()
            };
            if !y_ok {
                continue;
            }
            let row = (gy as usize) * gw;
            for gx in gx0..=gx1 {
                let px = grid.ox + gx * grid.step;
                let x_ok = if inclusive {
                    px >= r.x && px <= r.right()
                } else {
                    px > r.x && px < r.right()
                };
                if x_ok {
                    self.blocked_cell[row + (gx as usize)] = 1;
                }
            }
            if grid.w >= 2 {
                let h_row = (gy as usize) * (gw - 1);
                for gx in hx0..=hx1 {
                    let px_l = grid.ox + gx * grid.step;
                    if px_l < r.right() && px_l + grid.step > r.x {
                        self.blocked_edge_h[h_row + (gx as usize)] = 1;
                    }
                }
            }
        }
        if grid.h >= 2 {
            let (vy0, vy1) = grid_span(r.y, r.bottom(), grid.oy, grid.step, grid.h - 2);
            for gy in vy0..=vy1 {
                let py_t = grid.oy + gy * grid.step;
                if py_t >= r.bottom() || py_t + grid.step <= r.y {
                    continue;
                }
                let v_row = (gy as usize) * gw;
                for gx in gx0..=gx1 {
                    let px = grid.ox + gx * grid.step;
                    let x_ok = if inclusive {
                        px >= r.x && px <= r.right()
                    } else {
                        px > r.x && px < r.right()
                    };
                    if x_ok {
                        self.blocked_edge_v[v_row + (gx as usize)] = 1;
                    }
                }
            }
        }
    }

    fn mark_border_masks(&mut self, r: IntRect) {
        let grid = self.grid;
        let gw = grid.w as usize;
        let bump =
            |slice: &mut [u32], idx: usize, v: u32| slice[idx] = slice[idx].saturating_add(v);
        if grid.w >= 2 {
            let (hx0, hx1) = grid_span(r.x, r.right(), grid.ox, grid.step, grid.w - 2);
            let top = grid_line_idx(r.y, grid.oy, grid.step, grid.h);
            let bot = (r.bottom() != r.y)
                .then(|| grid_line_idx(r.bottom(), grid.oy, grid.step, grid.h))
                .flatten();
            for gy in [top, bot].into_iter().flatten() {
                for gx in hx0..=hx1 {
                    let px_l = grid.ox + gx * grid.step;
                    if px_l.max(r.x) < (px_l + grid.step).min(r.right()) {
                        bump(
                            &mut self.border_mask_h,
                            (gy as usize) * (gw - 1) + (gx as usize),
                            1 << 16,
                        );
                    }
                }
            }
            let (gy0, gy1) = grid_span(r.y, r.bottom(), grid.oy, grid.step, grid.h - 1);
            let (l0, l1) = grid_span(r.x, r.x, grid.ox, grid.step, grid.w - 2);
            let (r0, r1) = grid_span(r.right(), r.right(), grid.ox, grid.step, grid.w - 2);
            for gy in gy0..=gy1 {
                let py = grid.oy + gy * grid.step;
                if py <= r.y || py >= r.bottom() {
                    continue;
                }
                for gx in (l0..=l1).chain(r0.max(l1 + 1)..=r1) {
                    if r.contains_point_strict(grid.cell_point(gx, gy))
                        != r.contains_point_strict(grid.cell_point(gx + 1, gy))
                    {
                        bump(
                            &mut self.border_mask_h,
                            (gy as usize) * (gw - 1) + (gx as usize),
                            1,
                        );
                    }
                }
            }
        }
        if grid.h >= 2 {
            let (vy0, vy1) = grid_span(r.y, r.bottom(), grid.oy, grid.step, grid.h - 2);
            let left = grid_line_idx(r.x, grid.ox, grid.step, grid.w);
            let right = (r.right() != r.x)
                .then(|| grid_line_idx(r.right(), grid.ox, grid.step, grid.w))
                .flatten();
            for gx in [left, right].into_iter().flatten() {
                for gy in vy0..=vy1 {
                    let py_t = grid.oy + gy * grid.step;
                    if py_t.max(r.y) < (py_t + grid.step).min(r.bottom()) {
                        bump(
                            &mut self.border_mask_v,
                            (gy as usize) * gw + (gx as usize),
                            1 << 16,
                        );
                    }
                }
            }
            let (gx0, gx1) = grid_span(r.x, r.right(), grid.ox, grid.step, grid.w - 1);
            let (t0, t1) = grid_span(r.y, r.y, grid.oy, grid.step, grid.h - 2);
            let (b0, b1) = grid_span(r.bottom(), r.bottom(), grid.oy, grid.step, grid.h - 2);
            for gy in (t0..=t1).chain(b0.max(t1 + 1)..=b1) {
                for gx in gx0..=gx1 {
                    let px = grid.ox + gx * grid.step;
                    if px > r.x
                        && px < r.right()
                        && r.contains_point_strict(grid.cell_point(gx, gy))
                            != r.contains_point_strict(grid.cell_point(gx, gy + 1))
                    {
                        bump(
                            &mut self.border_mask_v,
                            (gy as usize) * gw + (gx as usize),
                            1,
                        );
                    }
                }
            }
        }
    }
}

fn grid_span(lo: i32, hi: i32, origin: i32, step: i32, max_idx: i32) -> (i32, i32) {
    if max_idx < 0 || step <= 0 {
        return (1, 0);
    }
    let a = ((lo - origin).div_euclid(step) - 1).clamp(0, max_idx);
    let b = ((hi - origin).div_euclid(step) + 1).clamp(0, max_idx);
    (a, b)
}

fn grid_line_idx(coord: i32, origin: i32, step: i32, limit: i32) -> Option<i32> {
    if (coord - origin).rem_euclid(step) != 0 {
        return None;
    }
    let idx = (coord - origin).div_euclid(step);
    (idx >= 0 && idx < limit).then_some(idx)
}

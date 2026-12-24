//! O(1) flat bitmask tracking occupied horizontal/vertical grid segments & cell visits.

use super::{GridDir, GridSpec};

const BIT_HORIZ_SEG: u8 = 0b0001;
const BIT_VERT_SEG: u8 = 0b0010;
const BIT_HORIZ_VISIT: u8 = 0b0100;
const BIT_VERT_VISIT: u8 = 0b1000;

pub(super) struct OccupancyGrid {
    gw: usize,
    bits: Vec<u8>,
}

impl OccupancyGrid {
    pub(super) fn new(grid: GridSpec) -> Self {
        Self {
            gw: grid.w as usize,
            bits: vec![0u8; grid.cell_count()],
        }
    }

    pub(super) fn record_cells(&mut self, cells: &[(i32, i32)]) {
        for win in cells.windows(2) {
            let (x0, y0) = win[0];
            let (x1, y1) = win[1];
            let idx0 = (y0 as usize) * self.gw + (x0 as usize);
            let idx1 = (y1 as usize) * self.gw + (x1 as usize);
            if y0 == y1 {
                let seg_idx = (y0 as usize) * self.gw + (x0.min(x1) as usize);
                if let Some(b) = self.bits.get_mut(seg_idx) {
                    *b |= BIT_HORIZ_SEG;
                }
                if let Some(b) = self.bits.get_mut(idx0) {
                    *b |= BIT_HORIZ_VISIT;
                }
                if let Some(b) = self.bits.get_mut(idx1) {
                    *b |= BIT_HORIZ_VISIT;
                }
            } else if x0 == x1 {
                let seg_idx = (y0.min(y1) as usize) * self.gw + (x0 as usize);
                if let Some(b) = self.bits.get_mut(seg_idx) {
                    *b |= BIT_VERT_SEG;
                }
                if let Some(b) = self.bits.get_mut(idx0) {
                    *b |= BIT_VERT_VISIT;
                }
                if let Some(b) = self.bits.get_mut(idx1) {
                    *b |= BIT_VERT_VISIT;
                }
            }
        }
    }

    pub(super) fn step_penalty(
        &self,
        cur: (i32, i32),
        next: (i32, i32),
        ndir: GridDir,
        cost_along: i32,
        cost_cross: i32,
    ) -> i32 {
        let (cx, cy) = cur;
        let (nx, ny) = next;
        let next_cell = (ny as usize) * self.gw + (nx as usize);
        let mut penalty = 0i32;
        if matches!(ndir, GridDir::East | GridDir::West) {
            let seg_cell = (cy as usize) * self.gw + (cx.min(nx) as usize);
            if (self.bits[seg_cell] & BIT_HORIZ_SEG) != 0 {
                penalty += cost_along;
            }
            if (self.bits[next_cell] & BIT_VERT_VISIT) != 0 {
                penalty += cost_cross;
            }
        } else {
            let seg_cell = (cy.min(ny) as usize) * self.gw + (cx as usize);
            if (self.bits[seg_cell] & BIT_VERT_SEG) != 0 {
                penalty += cost_along;
            }
            if (self.bits[next_cell] & BIT_HORIZ_VISIT) != 0 {
                penalty += cost_cross;
            }
        }
        penalty
    }
}

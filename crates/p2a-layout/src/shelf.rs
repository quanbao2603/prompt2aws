//! Deterministic horizontal shelf packing targeting a ~16:10 aspect ratio (pure integer math).

use std::collections::BTreeMap;

use crate::geometry::{snap_up_to_grid, IntPoint, IntSize};
use crate::layered::ComponentPlacement;

#[derive(Debug, Clone)]
pub struct PackedScope {
    pub size: IntSize,
    pub child_positions: BTreeMap<String, IntPoint>,
}

/// Packs connected components onto horizontal shelves targeting ~16:10 aspect ratio.
pub fn pack_components_shelf(
    components: &[ComponentPlacement],
    gap: i32,
    grid: i32,
) -> PackedScope {
    if components.is_empty() {
        return PackedScope {
            size: IntSize::ZERO,
            child_positions: BTreeMap::new(),
        };
    }

    let max_comp_w = components.iter().map(|c| c.size.w).max().unwrap_or(0);
    let total_area: u64 = components
        .iter()
        .map(|c| {
            let w = (c.size.w.saturating_add(gap)).max(1) as u64;
            let h = (c.size.h.saturating_add(gap)).max(1) as u64;
            w.saturating_mul(h)
        })
        .sum();
    // Target width ~= sqrt(total_area * 16 / 10) computed purely in integer arithmetic.
    let target_w_u64 = isqrt_u64(total_area.saturating_mul(16) / 10);
    let target_row_w = i32::try_from(target_w_u64)
        .unwrap_or(max_comp_w)
        .max(max_comp_w);

    let mut child_positions: BTreeMap<String, IntPoint> = BTreeMap::new();
    let mut cursor_x = 0i32;
    let mut cursor_y = 0i32;
    let mut row_h = 0i32;
    let mut total_w = 0i32;

    for comp in components {
        if cursor_x > 0 && cursor_x.saturating_add(comp.size.w) > target_row_w {
            cursor_x = 0;
            cursor_y = snap_up_to_grid(cursor_y.saturating_add(row_h).saturating_add(gap), grid);
            row_h = 0;
        }
        for (id, &rel) in &comp.positions {
            child_positions.insert(
                id.clone(),
                IntPoint::new(
                    cursor_x.saturating_add(rel.x),
                    cursor_y.saturating_add(rel.y),
                ),
            );
        }
        total_w = total_w.max(cursor_x.saturating_add(comp.size.w));
        row_h = row_h.max(comp.size.h);
        cursor_x = snap_up_to_grid(
            cursor_x.saturating_add(comp.size.w).saturating_add(gap),
            grid,
        );
    }

    let total_h = cursor_y.saturating_add(row_h);
    PackedScope {
        size: IntSize::new(total_w, total_h),
        child_positions,
    }
}

fn isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = n;
    let mut y = x.div_ceil(2);
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

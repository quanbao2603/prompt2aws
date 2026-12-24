//! Deterministic horizontal shelf packing targeting compact square-ish blocks for
//! multi-component scopes (~1.2:1) and ~16:10 for single components (pure integer math).

use std::collections::BTreeMap;

use crate::geometry::{snap_up_to_grid, IntPoint, IntSize};
use crate::layered::ComponentPlacement;

#[derive(Debug, Clone)]
pub struct PackedScope {
    pub size: IntSize,
    pub child_positions: BTreeMap<String, IntPoint>,
}

/// Packs connected components onto horizontal shelves targeting ~12:10 for multi-component
/// scopes (`components.len() >= 2`) and ~16:10 otherwise.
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
    // Target width ~= sqrt(total_area * 12 / 10) for multi-component scopes (compact
    // square-ish block) and sqrt(total_area * 16 / 10) for < 2 components, in pure integer math.
    let width_ratio_num: u64 = if components.len() >= 2 { 12 } else { 16 };
    let target_w_u64 = isqrt_u64(total_area.saturating_mul(width_ratio_num) / 10);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_comp(id: &str, w: i32, h: i32) -> ComponentPlacement {
        let mut positions = BTreeMap::new();
        positions.insert(id.to_string(), IntPoint::ZERO);
        ComponentPlacement {
            min_id: id.to_string(),
            is_isolated: true,
            size: IntSize::new(w, h),
            positions,
        }
    }

    #[test]
    fn shelf_packs_multi_component_scopes_into_compact_squareish_blocks() {
        // 6 identical components (200x120) with gap=48, grid=8:
        // 12/10 heuristic yields 2 per row (448x456, ratio ~0.98) rather than a 3x2 wide ribbon.
        let comps: Vec<ComponentPlacement> = (0..6)
            .map(|i| dummy_comp(&format!("c{i}"), 200, 120))
            .collect();
        let packed = pack_components_shelf(&comps, 48, 8);
        assert_eq!(packed.child_positions.len(), 6);
        assert!(
            packed.size.w * 10 <= packed.size.h * 14 && packed.size.h * 10 <= packed.size.w * 14,
            "expected compact square-ish block, got {}x{}",
            packed.size.w,
            packed.size.h
        );

        // Verify zero overlaps and deterministic spacing across all packed boxes.
        let boxes: Vec<(i32, i32, i32, i32)> = comps
            .iter()
            .filter_map(|c| {
                packed
                    .child_positions
                    .get(&c.min_id)
                    .map(|p| (p.x, p.y, p.x + c.size.w, p.y + c.size.h))
            })
            .collect();
        assert_eq!(boxes.len(), 6);
        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                let (ax0, ay0, ax1, ay1) = boxes[i];
                let (bx0, by0, bx1, by1) = boxes[j];
                let overlaps = ax0 < bx1 && ax1 > bx0 && ay0 < by1 && ay1 > by0;
                assert!(!overlaps, "components {i} and {j} overlapped");
            }
        }
    }
}

//! Candidate geometry generation for post-nudging orthogonal stub refinement.
//!
//! Generates grid-aligned candidate polylines for 4-point Z/U routes and 5+-point routes
//! with cramped entry/exit stubs, preserving exact start/end endpoints and splicing
//! back into the full polyline.

use crate::geometry::{simplify_orthogonal_polyline, snap_to_grid, IntPoint};

pub(super) const TARGET_MIN_STUB: i32 = 32;

fn seg_len(a: IntPoint, b: IntPoint) -> i32 {
    (a.x - b.x).abs().saturating_add((a.y - b.y).abs())
}

pub(super) fn try_refine_z_route(
    pts: &[IntPoint],
    label_w: i32,
    label_h: i32,
    grid: i32,
    accept: impl FnMut(&[IntPoint]) -> bool,
) -> Option<Vec<IntPoint>> {
    let horiz_z = pts[0].y == pts[1].y
        && pts[1].x == pts[2].x
        && pts[2].y == pts[3].y
        && pts[1].y != pts[2].y
        && pts[0].x != pts[3].x;
    let vert_z = pts[0].x == pts[1].x
        && pts[1].y == pts[2].y
        && pts[2].x == pts[3].x
        && pts[1].x != pts[2].x
        && pts[0].y != pts[3].y;
    if horiz_z {
        let dir = (pts[1].x - pts[0].x).signum();
        if dir == 0 || (pts[3].x - pts[2].x).signum() != dir {
            return None;
        }
        refine_z_axis(pts, true, dir, label_w, grid, accept)
    } else if vert_z {
        let dir = (pts[1].y - pts[0].y).signum();
        if dir == 0 || (pts[3].y - pts[2].y).signum() != dir {
            return None;
        }
        refine_z_axis(pts, false, dir, label_h, grid, accept)
    } else {
        None
    }
}

fn refine_z_axis(
    pts: &[IntPoint],
    horizontal: bool,
    dir: i32,
    label_axis: i32,
    grid: i32,
    mut accept: impl FnMut(&[IntPoint]) -> bool,
) -> Option<Vec<IntPoint>> {
    let axis_of = |p: IntPoint| if horizontal { p.x } else { p.y };
    let (p0, p3) = (axis_of(pts[0]), axis_of(pts[3]));
    let span = (p3 - p0).abs();
    if span < 48 {
        return None;
    }
    let orig_min = seg_len(pts[0], pts[1]).min(seg_len(pts[2], pts[3]));
    let min_stub = TARGET_MIN_STUB.min(span / 3).max(grid.min(span / 2));
    let (lo, hi) = if dir > 0 {
        (p0 + min_stub, p3 - min_stub)
    } else {
        (p3 + min_stub, p0 - min_stub)
    };
    if lo > hi {
        return None;
    }
    let mid = snap_to_grid((p0 + p3) / 2, grid).clamp(lo, hi);
    let preferred = if label_axis > 0 && (p3 - mid).abs() < label_axis + 24 {
        let raw = if dir > 0 {
            p3 - (label_axis + 24).max(min_stub)
        } else {
            p3 + (label_axis + 24).max(min_stub)
        };
        snap_to_grid(raw, grid).clamp(lo, hi)
    } else {
        mid
    };

    let step = grid.max(8);
    let max_k = ((hi - lo) / step).clamp(0, 64);
    for k in 0..=max_k {
        let offsets: [i32; 2] = if k == 0 { [0, 0] } else { [k, -k] };
        for off in offsets {
            let cand_axis = preferred.saturating_add(off * step).clamp(lo, hi);
            if (cand_axis - p0).abs().min((p3 - cand_axis).abs()) <= orig_min {
                continue;
            }
            let new_pts = if horizontal {
                vec![
                    pts[0],
                    IntPoint::new(cand_axis, pts[0].y),
                    IntPoint::new(cand_axis, pts[3].y),
                    pts[3],
                ]
            } else {
                vec![
                    pts[0],
                    IntPoint::new(pts[0].x, cand_axis),
                    IntPoint::new(pts[3].x, cand_axis),
                    pts[3],
                ]
            };
            let cleaned = simplify_orthogonal_polyline(new_pts);
            if accept(&cleaned) {
                return Some(cleaned);
            }
        }
    }
    None
}

/// Refines a 4-point U-route (same-side entry/exit, e.g. `Top -> Top`) by pushing the outer
/// connecting bar outward so both perpendicular stubs gain generous straight lead-in/out shafts.
pub(super) fn try_refine_u_route(
    pts: &[IntPoint],
    grid: i32,
    mut accept: impl FnMut(&[IntPoint]) -> bool,
) -> Option<Vec<IntPoint>> {
    let (a, b, c, d) = (pts[0], pts[1], pts[2], pts[3]);
    let horiz_bar =
        a.x == b.x && b.y == c.y && c.x == d.x && b.x != c.x && a.y != b.y && c.y != d.y;
    let vert_bar = a.y == b.y && b.x == c.x && c.y == d.y && b.y != c.y && a.x != b.x && c.x != d.x;
    if !horiz_bar && !vert_bar {
        return None;
    }
    if horiz_bar {
        let dir_a = (b.y - a.y).signum();
        let dir_d = (c.y - d.y).signum();
        if dir_a == 0 || dir_a != dir_d {
            return None;
        }
        let orig_stub = seg_len(a, b).min(seg_len(c, d));
        let anchor = if dir_a < 0 {
            a.y.min(d.y)
        } else {
            a.y.max(d.y)
        };
        try_u_stub_candidates(pts, grid, orig_stub, true, anchor, dir_a, &mut accept)
    } else {
        let dir_a = (b.x - a.x).signum();
        let dir_d = (c.x - d.x).signum();
        if dir_a == 0 || dir_a != dir_d {
            return None;
        }
        let orig_stub = seg_len(a, b).min(seg_len(c, d));
        let anchor = if dir_a < 0 {
            a.x.min(d.x)
        } else {
            a.x.max(d.x)
        };
        try_u_stub_candidates(pts, grid, orig_stub, false, anchor, dir_a, &mut accept)
    }
}

fn try_u_stub_candidates(
    pts: &[IntPoint],
    grid: i32,
    orig_stub: i32,
    horiz_bar: bool,
    anchor: i32,
    dir: i32,
    accept: &mut impl FnMut(&[IntPoint]) -> bool,
) -> Option<Vec<IntPoint>> {
    let (a, b, c, d) = (pts[0], pts[1], pts[2], pts[3]);
    let snap_out = |target: i32| match dir {
        -1 => (target).div_euclid(grid) * grid,
        1 => (target + grid - 1).div_euclid(grid) * grid,
        _ => target,
    };
    let step = grid.max(8);
    for &t in &[TARGET_MIN_STUB, 24, TARGET_MIN_STUB + 8, 16] {
        if t <= orig_stub {
            continue;
        }
        let target_coord = snap_out(anchor + dir * t);
        for k in 0..=4 {
            let off = k * step;
            let cand_coords = if k == 0 {
                vec![target_coord]
            } else {
                vec![target_coord + dir * off, target_coord - dir * off]
            };
            for cand_coord in cand_coords {
                let new_stub = (cand_coord - anchor).abs();
                if new_stub <= orig_stub || new_stub > TARGET_MIN_STUB + 32 {
                    continue;
                }
                let new_pts = if horiz_bar {
                    vec![
                        a,
                        IntPoint::new(b.x, cand_coord),
                        IntPoint::new(c.x, cand_coord),
                        d,
                    ]
                } else {
                    vec![
                        a,
                        IntPoint::new(cand_coord, b.y),
                        IntPoint::new(cand_coord, c.y),
                        d,
                    ]
                };
                let cleaned = simplify_orthogonal_polyline(new_pts);
                if cleaned.len() == 4 && accept(&cleaned) {
                    return Some(cleaned);
                }
            }
        }
    }
    None
}

pub(super) fn try_refine_end(
    pts: &[IntPoint],
    is_tail: bool,
    grid: i32,
    mut accept: impl FnMut(&[IntPoint]) -> bool,
) -> Option<Vec<IntPoint>> {
    let n = pts.len();
    let mut win: Vec<IntPoint> = if is_tail {
        pts[n - 4..n].to_vec()
    } else {
        pts[..4].iter().rev().copied().collect()
    };
    let (a, b, c, d) = (win[0], win[1], win[2], win[3]);
    let horiz = a.y == b.y && c.y == d.y && b.x == c.x && b.y != c.y && a.y != d.y;
    let vert = a.x == b.x && c.x == d.x && b.y == c.y && b.x != c.x && a.x != d.x;
    let splice = |w: &[IntPoint]| -> Vec<IntPoint> {
        if is_tail {
            let mut v = Vec::with_capacity(n + 2);
            v.extend_from_slice(&pts[..n - 4]);
            v.extend_from_slice(w);
            v
        } else {
            let mut v = Vec::with_capacity(n + 2);
            v.extend(w.iter().rev().copied());
            v.extend_from_slice(&pts[4..]);
            v
        }
    };

    if horiz || vert {
        let (a_axis, d_axis, b_axis, orig_last) = if horiz {
            (a.x, d.x, b.x, (d.x - c.x).abs())
        } else {
            (a.y, d.y, b.y, (d.y - c.y).abs())
        };
        let dir = (d_axis - a_axis).signum();
        if dir != 0 && (b_axis - a_axis).signum() == dir {
            let span = (d_axis - a_axis).abs();
            if span >= 48 {
                let min_stub = TARGET_MIN_STUB.min(span / 3).max(grid.min(span / 2));
                let (lo, hi) = if dir > 0 {
                    (a_axis + 16, d_axis - min_stub)
                } else {
                    (d_axis + min_stub, a_axis - 16)
                };
                if lo <= hi {
                    let target_stub = (orig_last + 8).max(min_stub).min(TARGET_MIN_STUB);
                    let raw = if dir > 0 {
                        d_axis - target_stub
                    } else {
                        d_axis + target_stub
                    };
                    let step = grid.max(8);
                    let preferred = snap_to_grid(raw, grid).clamp(lo, hi);
                    let max_k = ((hi - lo) / step).clamp(0, 32);
                    for k in 0..=max_k {
                        let offsets: [i32; 2] = if k == 0 { [0, 0] } else { [k, -k] };
                        for off in offsets {
                            let cand_axis = preferred.saturating_add(off * step).clamp(lo, hi);
                            if (d_axis - cand_axis).abs() <= orig_last {
                                continue;
                            }
                            win[1] = if horiz {
                                IntPoint::new(cand_axis, b.y)
                            } else {
                                IntPoint::new(b.x, cand_axis)
                            };
                            win[2] = if horiz {
                                IntPoint::new(cand_axis, c.y)
                            } else {
                                IntPoint::new(c.x, cand_axis)
                            };
                            let cleaned = simplify_orthogonal_polyline(splice(&win));
                            if accept(&cleaned) {
                                return Some(cleaned);
                            }
                        }
                    }
                }
            }
        }
    }

    // U-end refinement: parallel anti-parallel stubs `a -> b` and `d -> c` along same axis.
    let u_horiz = a.x == b.x && c.x == d.x && b.y == c.y && b.y != a.y && c.y != d.y;
    let u_vert = a.y == b.y && c.y == d.y && b.x == c.x && b.x != a.x && c.x != d.x;
    if u_horiz || u_vert {
        let (dir_d, orig_stub, anchor) = if u_horiz {
            ((c.y - d.y).signum(), seg_len(a, b).min(seg_len(c, d)), d.y)
        } else {
            ((c.x - d.x).signum(), seg_len(a, b).min(seg_len(c, d)), d.x)
        };
        if dir_d != 0 {
            let snap_out = |target: i32| match dir_d {
                -1 => target.div_euclid(grid) * grid,
                1 => (target + grid - 1).div_euclid(grid) * grid,
                _ => target,
            };
            for &t in &[TARGET_MIN_STUB, 24, TARGET_MIN_STUB + 8, 16] {
                if t <= orig_stub {
                    continue;
                }
                let cand_coord = snap_out(anchor + dir_d * t);
                win[1] = if u_horiz {
                    IntPoint::new(b.x, cand_coord)
                } else {
                    IntPoint::new(cand_coord, b.y)
                };
                win[2] = if u_horiz {
                    IntPoint::new(c.x, cand_coord)
                } else {
                    IntPoint::new(cand_coord, c.y)
                };
                let cleaned = simplify_orthogonal_polyline(splice(&win));
                if accept(&cleaned) {
                    return Some(cleaned);
                }
            }
        }
    }
    None
}

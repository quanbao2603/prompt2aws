use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::LayoutError;

/// Integer 2D point in diagram space (1 unit = 1 logical px).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct IntPoint {
    pub x: i32,
    pub y: i32,
}

impl IntPoint {
    pub const ZERO: Self = Self { x: 0, y: 0 };

    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    pub fn translate_checked(self, dx: i32, dy: i32, bound: i32) -> Result<Self, LayoutError> {
        let x = checked_add_bound(self.x, dx, bound)?;
        let y = checked_add_bound(self.y, dy, bound)?;
        Ok(Self { x, y })
    }

    pub fn manhattan_distance(self, other: Self) -> i64 {
        (i64::from(self.x) - i64::from(other.x)).abs()
            + (i64::from(self.y) - i64::from(other.y)).abs()
    }
}

/// Non-negative integer 2D dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct IntSize {
    pub w: i32,
    pub h: i32,
}

impl IntSize {
    pub const ZERO: Self = Self { w: 0, h: 0 };

    pub const fn new(w: i32, h: i32) -> Self {
        Self { w, h }
    }
}

/// Axis-aligned integer rectangle with top-left `(x, y)` and non-negative `(w, h)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct IntRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IntRect {
    pub const ZERO: Self = Self {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    };

    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn new_checked(x: i32, y: i32, w: i32, h: i32, bound: i32) -> Result<Self, LayoutError> {
        if w < 0 || h < 0 {
            return Err(LayoutError::InternalInvariant {
                detail: "negative rectangle dimension",
            });
        }
        check_coord_bound(x, bound)?;
        check_coord_bound(y, bound)?;
        let _ = checked_add_bound(x, w, bound)?;
        let _ = checked_add_bound(y, h, bound)?;
        Ok(Self { x, y, w, h })
    }

    pub fn right_checked(self, bound: i32) -> Result<i32, LayoutError> {
        checked_add_bound(self.x, self.w, bound)
    }

    pub fn bottom_checked(self, bound: i32) -> Result<i32, LayoutError> {
        checked_add_bound(self.y, self.h, bound)
    }

    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    pub const fn center(self) -> IntPoint {
        IntPoint {
            x: self.x.saturating_add(self.w / 2),
            y: self.y.saturating_add(self.h / 2),
        }
    }

    pub const fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    /// True if the interiors of both rectangles overlap (positive shared area).
    /// Touching edges only does NOT count as strict overlap.
    pub const fn intersects_strict(self, other: Self) -> bool {
        if self.is_empty() || other.is_empty() {
            return false;
        }
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }

    /// True if rectangles overlap or share a boundary point.
    pub const fn intersects_inclusive(self, other: Self) -> bool {
        self.x <= other.right()
            && self.right() >= other.x
            && self.y <= other.bottom()
            && self.bottom() >= other.y
    }

    /// True if `inner` lies completely inside (or on the boundary of) `self`.
    pub const fn contains_rect(self, inner: Self) -> bool {
        inner.x >= self.x
            && inner.y >= self.y
            && inner.right() <= self.right()
            && inner.bottom() <= self.bottom()
    }

    /// True if point `p` lies strictly inside `self`.
    pub const fn contains_point_strict(self, p: IntPoint) -> bool {
        p.x > self.x && p.x < self.right() && p.y > self.y && p.y < self.bottom()
    }

    /// True if point `p` lies inside or on the boundary of `self`.
    pub const fn contains_point_inclusive(self, p: IntPoint) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub fn inflate_checked(self, pad_x: i32, pad_y: i32, bound: i32) -> Result<Self, LayoutError> {
        let nx = checked_sub_bound(self.x, pad_x, bound)?;
        let ny = checked_sub_bound(self.y, pad_y, bound)?;
        let nr = checked_add_bound(self.right_checked(bound)?, pad_x, bound)?;
        let nb = checked_add_bound(self.bottom_checked(bound)?, pad_y, bound)?;
        let nw = checked_sub_bound(nr, nx, bound)?;
        let nh = checked_sub_bound(nb, ny, bound)?;
        Self::new_checked(nx, ny, nw.max(0), nh.max(0), bound)
    }

    pub fn translate_checked(self, dx: i32, dy: i32, bound: i32) -> Result<Self, LayoutError> {
        let nx = checked_add_bound(self.x, dx, bound)?;
        let ny = checked_add_bound(self.y, dy, bound)?;
        Self::new_checked(nx, ny, self.w, self.h, bound)
    }

    pub fn union_checked(self, other: Self, bound: i32) -> Result<Self, LayoutError> {
        let min_x = self.x.min(other.x);
        let min_y = self.y.min(other.y);
        let max_r = self.right_checked(bound)?.max(other.right_checked(bound)?);
        let max_b = self
            .bottom_checked(bound)?
            .max(other.bottom_checked(bound)?);
        let w = checked_sub_bound(max_r, min_x, bound)?;
        let h = checked_sub_bound(max_b, min_y, bound)?;
        Self::new_checked(min_x, min_y, w, h, bound)
    }

    pub fn area_u64(self) -> u64 {
        if self.is_empty() {
            return 0;
        }
        (self.w as u64).saturating_mul(self.h as u64)
    }
}

/// Directed line segment between two integer points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Segment {
    pub a: IntPoint,
    pub b: IntPoint,
}

impl Segment {
    pub const fn new(a: IntPoint, b: IntPoint) -> Self {
        Self { a, b }
    }

    pub const fn is_horizontal(self) -> bool {
        self.a.y == self.b.y && self.a.x != self.b.x
    }

    pub const fn is_vertical(self) -> bool {
        self.a.x == self.b.x && self.a.y != self.b.y
    }

    pub const fn is_degenerate(self) -> bool {
        self.a.x == self.b.x && self.a.y == self.b.y
    }

    pub const fn is_orthogonal(self) -> bool {
        self.a.x == self.b.x || self.a.y == self.b.y
    }

    pub fn length(self) -> i64 {
        self.a.manhattan_distance(self.b)
    }

    /// True if this orthogonal segment passes strictly through the interior of `rect`.
    pub fn orthogonal_intersects_rect_interior(self, rect: IntRect) -> bool {
        if rect.is_empty() || self.is_degenerate() {
            return false;
        }
        if self.is_horizontal() {
            let y = self.a.y;
            if y <= rect.y || y >= rect.bottom() {
                return false;
            }
            let min_x = self.a.x.min(self.b.x);
            let max_x = self.a.x.max(self.b.x);
            min_x < rect.right() && max_x > rect.x
        } else if self.is_vertical() {
            let x = self.a.x;
            if x <= rect.x || x >= rect.right() {
                return false;
            }
            let min_y = self.a.y.min(self.b.y);
            let max_y = self.a.y.max(self.b.y);
            min_y < rect.bottom() && max_y > rect.y
        } else {
            // Conservative axis-aligned bounding box check for non-orthogonal straight edges.
            let seg_box = IntRect::new(
                self.a.x.min(self.b.x),
                self.a.y.min(self.b.y),
                (self.a.x - self.b.x).abs(),
                (self.a.y - self.b.y).abs(),
            );
            seg_box.intersects_strict(rect)
        }
    }

    /// True if two orthogonal segments cross perpendicularly at an interior point.
    pub fn orthogonal_crosses(self, other: Self) -> bool {
        if self.is_horizontal() && other.is_vertical() {
            let x = other.a.x;
            let y = self.a.y;
            let sx0 = self.a.x.min(self.b.x);
            let sx1 = self.a.x.max(self.b.x);
            let oy0 = other.a.y.min(other.b.y);
            let oy1 = other.a.y.max(other.b.y);
            x > sx0 && x < sx1 && y > oy0 && y < oy1
        } else if self.is_vertical() && other.is_horizontal() {
            other.orthogonal_crosses(self)
        } else {
            false
        }
    }

    /// True if two segments are collinear and share a positive-length sub-interval.
    pub fn collinear_overlaps(self, other: Self) -> bool {
        if self.is_horizontal() && other.is_horizontal() && self.a.y == other.a.y {
            let a0 = self.a.x.min(self.b.x);
            let a1 = self.a.x.max(self.b.x);
            let b0 = other.a.x.min(other.b.x);
            let b1 = other.a.x.max(other.b.x);
            a0.max(b0) < a1.min(b1)
        } else if self.is_vertical() && other.is_vertical() && self.a.x == other.a.x {
            let a0 = self.a.y.min(self.b.y);
            let a1 = self.a.y.max(self.b.y);
            let b0 = other.a.y.min(other.b.y);
            let b1 = other.a.y.max(other.b.y);
            a0.max(b0) < a1.min(b1)
        } else {
            false
        }
    }
}

pub fn check_coord_bound(val: i32, bound: i32) -> Result<i32, LayoutError> {
    if val < -bound || val > bound {
        return Err(LayoutError::LimitExceeded {
            limit: "coord_bound",
            actual: val.unsigned_abs() as usize,
            max: bound.unsigned_abs() as usize,
        });
    }
    Ok(val)
}

pub fn checked_add_bound(a: i32, b: i32, bound: i32) -> Result<i32, LayoutError> {
    let sum = a.checked_add(b).ok_or(LayoutError::LimitExceeded {
        limit: "coord_bound",
        actual: usize::MAX,
        max: bound.unsigned_abs() as usize,
    })?;
    check_coord_bound(sum, bound)
}

pub fn checked_sub_bound(a: i32, b: i32, bound: i32) -> Result<i32, LayoutError> {
    let diff = a.checked_sub(b).ok_or(LayoutError::LimitExceeded {
        limit: "coord_bound",
        actual: usize::MAX,
        max: bound.unsigned_abs() as usize,
    })?;
    check_coord_bound(diff, bound)
}

/// Round an integer to the nearest multiple of `grid` (ties round toward +infinity).
pub fn snap_to_grid(value: i32, grid: i32) -> i32 {
    if grid <= 1 {
        return value;
    }
    let rem = value.rem_euclid(grid);
    if rem * 2 >= grid {
        value.saturating_add(grid - rem)
    } else {
        value.saturating_sub(rem)
    }
}

/// Round a non-negative length up to a multiple of `grid`.
pub fn snap_up_to_grid(value: i32, grid: i32) -> i32 {
    if grid <= 1 || value <= 0 {
        return value.max(0);
    }
    let rem = value.rem_euclid(grid);
    if rem == 0 {
        value
    } else {
        value.saturating_add(grid - rem)
    }
}

/// Remove consecutive duplicate points and merge consecutive collinear segments.
pub fn simplify_orthogonal_polyline(points: Vec<IntPoint>) -> Vec<IntPoint> {
    let mut dedup: Vec<IntPoint> = Vec::with_capacity(points.len());
    for pt in points {
        if dedup.last().copied() != Some(pt) {
            dedup.push(pt);
        }
    }
    if dedup.len() <= 2 {
        return dedup;
    }
    let mut out: Vec<IntPoint> = Vec::with_capacity(dedup.len());
    out.push(dedup[0]);
    for idx in 1..(dedup.len() - 1) {
        let prev = out[out.len() - 1];
        let curr = dedup[idx];
        let next = dedup[idx + 1];
        let collinear_h = prev.y == curr.y && curr.y == next.y;
        let collinear_v = prev.x == curr.x && curr.x == next.x;
        if !collinear_h && !collinear_v {
            out.push(curr);
        }
    }
    if let Some(&last) = dedup.last() {
        if out.last().copied() != Some(last) {
            out.push(last);
        }
    }
    out
}

/// Deterministically finds all `(i, j)` (`i < j`) pairs whose rectangles overlap inclusively,
/// using a `256px` spatial grid when `rects.len() > 64` to avoid quadratic blowup on 5,000-edge pages.
pub(crate) fn overlapping_rect_pairs(rects: &[Option<IntRect>]) -> Vec<(usize, usize)> {
    let n = rects.len();
    if n <= 64 {
        let mut pairs = Vec::new();
        for i in 0..n {
            let Some(ra) = rects[i] else { continue };
            for (j, slot) in rects.iter().enumerate().skip(i + 1) {
                let Some(rb) = *slot else { continue };
                if ra.intersects_inclusive(rb) {
                    pairs.push((i, j));
                }
            }
        }
        return pairs;
    }

    const CELL: i32 = 256;
    let mut cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
    for (idx, slot) in rects.iter().enumerate() {
        let Some(r) = *slot else { continue };
        let cx0 = r.x.div_euclid(CELL);
        let cx1 = r.right().div_euclid(CELL);
        let cy0 = r.y.div_euclid(CELL);
        let cy1 = r.bottom().div_euclid(CELL);
        for cx in cx0..=cx1 {
            for cy in cy0..=cy1 {
                cells.entry((cx, cy)).or_default().push(idx);
            }
        }
    }

    let mut unique: BTreeSet<(usize, usize)> = BTreeSet::new();
    for bucket in cells.values() {
        if bucket.len() < 2 {
            continue;
        }
        for a in 0..bucket.len() {
            let i = bucket[a];
            let Some(ra) = rects[i] else { continue };
            for &j in bucket.iter().skip(a + 1) {
                let (lo, hi) = if i < j { (i, j) } else { (j, i) };
                if lo == hi {
                    continue;
                }
                let Some(rb) = rects[j] else { continue };
                if ra.intersects_inclusive(rb) {
                    unique.insert((lo, hi));
                }
            }
        }
    }
    unique.into_iter().collect()
}

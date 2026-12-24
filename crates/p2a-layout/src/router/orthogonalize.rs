//! Minimal orthogonal elbow insertion for arbitrary waypoint chains.

use crate::geometry::{simplify_orthogonal_polyline, IntPoint};

/// Inserts minimal orthogonal elbows between consecutive points that differ in both X and Y.
pub fn orthogonalize_waypoint_chain(points: &[IntPoint]) -> Vec<IntPoint> {
    if points.len() <= 1 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(points.len() * 2);
    out.push(points[0]);
    for &next in &points[1..] {
        if let Some(&prev) = out.last() {
            if prev.x != next.x && prev.y != next.y {
                out.push(IntPoint::new(next.x, prev.y));
            }
            if prev != next {
                out.push(next);
            }
        }
    }
    simplify_orthogonal_polyline(out)
}

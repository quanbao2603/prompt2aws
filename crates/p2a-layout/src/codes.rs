//! Stable machine-readable diagnostic codes emitted by `p2a-layout`.
//!
//! Blocking override validation codes (`LAYOUT_NON_FINITE_NUMBER`,
//! `LAYOUT_INVALID_DIMENSIONS`, `LAYOUT_PORT_OFFSET_OUT_OF_RANGE`) and
//! `LAYOUT_ORPHAN_OVERRIDE` are re-exported from `p2a_schema::error_codes`
//! to avoid duplicate definitions.

pub use p2a_schema::error_codes::{
    LAYOUT_INVALID_DIMENSIONS, LAYOUT_NON_FINITE_NUMBER, LAYOUT_ORPHAN_OVERRIDE,
    LAYOUT_PORT_OFFSET_OUT_OF_RANGE,
};

/// `pinned: true` is missing either `x` or `y`; position pin ignored.
pub const LAYOUT_PIN_INCOMPLETE: &str = "LAYOUT_PIN_INCOMPLETE";

/// Override coordinate or dimension is finite but exceeds `±coord_bound`; ignored.
pub const LAYOUT_PIN_OUT_OF_RANGE: &str = "LAYOUT_PIN_OUT_OF_RANGE";

/// Two user-pinned elements overlap; both pinned positions are preserved.
pub const LAYOUT_PINNED_OVERLAP: &str = "LAYOUT_PINNED_OVERLAP";

/// A pinned container was expanded to enclose a pinned descendant (node > container).
pub const LAYOUT_CONTAINER_PIN_EXPANDED: &str = "LAYOUT_CONTAINER_PIN_EXPANDED";

/// Container `w`/`h` override was smaller than required content and was grown.
pub const LAYOUT_PINNED_SIZE_GROWN: &str = "LAYOUT_PINNED_SIZE_GROWN";

/// Sibling push resolution reached its deterministic iteration cap.
pub const LAYOUT_PIN_PUSH_LIMIT_REACHED: &str = "LAYOUT_PIN_PUSH_LIMIT_REACHED";

/// More edges attach to a single side than discrete grid slots allow; ports shared.
pub const LAYOUT_PORT_OVERFLOW: &str = "LAYOUT_PORT_OVERFLOW";

/// Nudging could not separate all collinear overlapping segments within free channel space.
pub const LAYOUT_EDGE_OVERLAP_UNRESOLVED: &str = "LAYOUT_EDGE_OVERLAP_UNRESOLVED";

/// A* router exceeded its cell/expansion budget and fell back to a controlled L/Z route.
pub const LAYOUT_ROUTE_FALLBACK: &str = "LAYOUT_ROUTE_FALLBACK";

/// A user-pinned waypoint route intersects an unrelated node body or label.
pub const LAYOUT_PINNED_ROUTE_CROSSES_NODE: &str = "LAYOUT_PINNED_ROUTE_CROSSES_NODE";

/// Requested `theme.edge_routing` (`bezier`) fell back to orthogonal geometry in v1.
pub const LAYOUT_ROUTING_STYLE_FALLBACK: &str = "LAYOUT_ROUTING_STYLE_FALLBACK";

/// Label exceeded `max_label_lines`; box width was widened so no text is truncated.
pub const LAYOUT_LABEL_TOO_LONG: &str = "LAYOUT_LABEL_TOO_LONG";

/// No completely free edge label candidate was found; least-overlapping candidate chosen.
pub const LAYOUT_LABEL_OVERLAP_UNRESOLVED: &str = "LAYOUT_LABEL_OVERLAP_UNRESOLVED";

/// Edge label exceeded bounded chip dimensions (160px x 2 lines) and was ellipsized on render.
pub const LAYOUT_EDGE_LABEL_TRUNCATED: &str = "LAYOUT_EDGE_LABEL_TRUNCATED";

/// Bounded edge-label collision search hit its deterministic per-page check cap.
pub const LAYOUT_LABEL_SEARCH_BUDGET_EXHAUSTED: &str = "LAYOUT_LABEL_SEARCH_BUDGET_EXHAUSTED";

/// User-pinned ports, waypoints, or node/container pins form an infeasible geometric constraint;
/// manual overrides were preserved verbatim.
pub const LAYOUT_INFEASIBLE_MANUAL_PIN: &str = "LAYOUT_INFEASIBLE_MANUAL_PIN";

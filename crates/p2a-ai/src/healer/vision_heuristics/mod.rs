//! Pure deterministic Vision connectivity & AWS edge sanity heuristics.

mod label_checks;
mod layout_checks;

/// Diagnostic code emitted when a Vision reconstruction leaves a populated `component_group`
/// completely isolated with zero cross-group edges.
pub const AI_VISION_DISCONNECTED_GROUP_CODE: &str = "AI_VISION_DISCONNECTED_GROUP";

/// Diagnostic code emitted when a Vision reconstruction leaves a node with zero incident edges
/// on a diagram containing 4 or more nodes.
pub const AI_VISION_ISOLATED_NODE_CODE: &str = "AI_VISION_ISOLATED_NODE";

/// Diagnostic code emitted when a Vision reconstruction contains an AWS edge topology anomaly
/// (e.g. database fan-out to 3+ services, or governance/billing service sitting in front of edge ingress).
pub use crate::healer::vision_classify::AI_VISION_EDGE_SANITY_CODE;

/// General Pass-2 prompt code used when auditing complex Vision diagrams (`>= 8` nodes and `>= 6` edges)
/// even when zero heuristic anomalies fired.
pub const AI_VISION_EDGE_AUDIT_CODE: &str = "AI_VISION_EDGE_AUDIT";

pub use label_checks::find_suspicious_aws_edge_anomalies;
pub(crate) use layout_checks::collect_vision_audit_issues;
pub use layout_checks::{
    find_disconnected_component_groups, find_isolated_vision_nodes, DisconnectedComponentGroup,
};

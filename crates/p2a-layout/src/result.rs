use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::{EdgeRoutingStyle, LabelPosition, PortSide};
use p2a_schema::{AnnotationKind, ValidationIssue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::LayoutError;
use crate::geometry::{IntPoint, IntRect};
use crate::limits::LayoutLimits;
use crate::metrics::LayoutMetrics;

/// Engine contract version baked into every `LayoutResult` and snapshot.
pub const LAYOUT_ENGINE_VERSION: u32 = 2;

/// Stability mode controlling layout determinism vs incremental preservation (Chặng 2F.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StabilityMode {
    #[default]
    FullDeterministic,
    IncrementalPreserve,
}

/// Configuration options for `layout_page` / `layout_document`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LayoutOptions {
    pub grid: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics_override: Option<LayoutMetrics>,
    #[serde(default)]
    pub limits: LayoutLimits,
    #[serde(default)]
    pub stability_mode: StabilityMode,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            grid: 8,
            metrics_override: None,
            limits: LayoutLimits::default(),
            stability_mode: StabilityMode::FullDeterministic,
        }
    }
}

impl LayoutOptions {
    pub fn validate(&self) -> Result<(), LayoutError> {
        if self.grid <= 0 || self.grid > 64 {
            return Err(LayoutError::InvalidOptions {
                reason: "grid must be in 1..=64",
            });
        }
        self.limits.validate()?;
        if let Some(metrics) = &self.metrics_override {
            metrics.validate(self.limits.coord_bound)?;
        }
        Ok(())
    }

    /// Deterministic SHA-256 hash over canonical JSON representation of options + engine version (H7).
    pub fn canonical_hash(&self) -> Result<String, LayoutError> {
        #[derive(Serialize)]
        struct CanonicalOptionsEnvelope<'a> {
            engine_version: u32,
            options: &'a LayoutOptions,
        }
        let envelope = CanonicalOptionsEnvelope {
            engine_version: LAYOUT_ENGINE_VERSION,
            options: self,
        };
        let bytes = serde_json::to_vec(&envelope).map_err(|_| LayoutError::InternalInvariant {
            detail: "failed to serialize LayoutOptions canonically",
        })?;
        let digest = Sha256::digest(&bytes);
        Ok(format!("sha256:{}", hex::encode(digest)))
    }
}

/// Derived complete integer geometry for one architecture page.
///
/// This is strictly a derived projection and never mutates the canonical `ArchitectureDocument`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LayoutResult {
    pub page_id: String,
    pub layout_version: u32,
    pub options_hash: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub bounds: IntRect,
    pub containers: BTreeMap<String, ContainerGeometry>,
    pub nodes: BTreeMap<String, NodeGeometry>,
    pub edges: BTreeMap<String, EdgeRoute>,
    pub annotations: BTreeMap<String, AnnotationGeometry>,
    pub hidden_ids: BTreeSet<String>,
    pub diagnostics: Vec<ValidationIssue>,
    pub stats: LayoutStats,
    pub quality: LayoutQualityMetrics,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ContainerGeometry {
    pub id: String,
    pub parent: Option<String>,
    pub depth: u16,
    pub outer_rect: IntRect,
    pub header_rect: IntRect,
    pub icon_rect: Option<IntRect>,
    pub title_rect: IntRect,
    pub content_rect: IntRect,
    pub collapsed: bool,
    pub pinned: bool,
    pub ports: Vec<AssignedPort>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeGeometry {
    pub id: String,
    pub parent: Option<String>,
    pub body_rect: IntRect,
    pub label_rect: IntRect,
    pub label_lines: Vec<String>,
    pub subtitle_lines: Vec<String>,
    pub label_position: LabelPosition,
    pub pinned: bool,
    pub ports: Vec<AssignedPort>,
}

impl NodeGeometry {
    /// Combined bounding rectangle covering both icon body and label.
    pub fn total_bounds(&self) -> IntRect {
        if self.label_rect.is_empty() {
            return self.body_rect;
        }
        let min_x = self.body_rect.x.min(self.label_rect.x);
        let min_y = self.body_rect.y.min(self.label_rect.y);
        let max_r = self.body_rect.right().max(self.label_rect.right());
        let max_b = self.body_rect.bottom().max(self.label_rect.bottom());
        IntRect::new(
            min_x,
            min_y,
            max_r.saturating_sub(min_x),
            max_b.saturating_sub(min_y),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct AssignedPort {
    pub edge_id: String,
    pub is_source: bool,
    pub side: PortSide,
    /// Relative position along the attached side in permille (`0..=1000`).
    pub offset_permille: u16,
    pub point: IntPoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RouteOrigin {
    AutoOrthogonal,
    AutoStraight,
    PinnedWaypoints,
    FallbackOrthogonal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct EdgeRoute {
    pub id: String,
    pub from: String,
    pub to: String,
    /// Effective visible endpoints after collapsed-ancestor lifting.
    pub effective_from: String,
    pub effective_to: String,
    pub points: Vec<IntPoint>,
    pub source_side: PortSide,
    pub target_side: PortSide,
    pub origin: RouteOrigin,
    pub label_rect: Option<IntRect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub label_lines: Vec<String>,
    #[serde(default)]
    pub label_truncated: bool,
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_style: Option<EdgeRoutingStyle>,
}

fn default_note_kind() -> AnnotationKind {
    AnnotationKind::Note
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct AnnotationGeometry {
    pub id: String,
    #[serde(default = "default_note_kind")]
    pub kind: AnnotationKind,
    pub parent: Option<String>,
    pub attach_to: Option<String>,
    pub rect: IntRect,
    pub lines: Vec<String>,
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LayoutStats {
    pub crossing_sweeps_run: usize,
    pub pin_push_iterations: usize,
    pub router_grid_step: i32,
    pub router_cells_expanded: usize,
    pub fallback_route_count: usize,
    pub nudged_segments: usize,
}

/// Hard layout invariants that MUST equal 0 on golden fixtures.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct HardQualityMetrics {
    pub node_overlaps: usize,
    pub containment_violations: usize,
    pub sibling_container_overlaps: usize,
    pub edge_node_intersections: usize,
    pub non_orthogonal_segments: usize,
    pub collinear_edge_overlaps: usize,
    pub non_finite_or_overflow: usize,
}

impl HardQualityMetrics {
    pub fn total_violations(&self) -> usize {
        self.node_overlaps
            + self.containment_violations
            + self.sibling_container_overlaps
            + self.edge_node_intersections
            + self.non_orthogonal_segments
            + self.collinear_edge_overlaps
            + self.non_finite_or_overflow
    }

    pub fn is_clean(&self) -> bool {
        self.total_violations() == 0
    }
}

/// Soft layout quality metrics tracked by baseline ratcheting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct SoftQualityMetrics {
    pub edge_crossings: usize,
    pub total_bends: usize,
    pub total_edge_length: u64,
    pub bounds_area: u64,
    /// `round(bounds.w * 1000 / bounds.h)` computed purely in integer arithmetic.
    pub aspect_ratio_permille: u32,
    pub label_overlaps: usize,
    pub fallback_routes: usize,
    pub unresolved_overlaps: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LayoutQualityMetrics {
    pub hard: HardQualityMetrics,
    pub soft: SoftQualityMetrics,
    #[serde(default)]
    pub edge_label_body_overlaps: u32,
    #[serde(default)]
    pub edge_label_header_overlaps: u32,
    #[serde(default)]
    pub edge_label_annotation_overlaps: u32,
    #[serde(default)]
    pub edge_label_label_overlaps: u32,
    #[serde(default)]
    pub edge_label_foreign_wire_overlaps: u32,
    #[serde(default)]
    pub edge_label_own_wire_non_anchor_overlaps: u32,
    #[serde(default)]
    pub missing_visible_edge_labels: u32,
    #[serde(default)]
    pub truncated_edge_labels: u32,
    #[serde(default)]
    pub label_search_checks: u64,
    #[serde(default)]
    pub label_search_budget_exhausted: bool,
}

#[cfg(feature = "json-schema")]
pub fn layout_result_json_schema() -> schemars::schema::RootSchema {
    schemars::schema_for!(LayoutResult)
}

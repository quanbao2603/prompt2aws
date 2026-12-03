use p2a_schema::layout::NodeDisplayMode;
use p2a_schema::{Container, ContainerKind, NodeKind};
use serde::{Deserialize, Serialize};

use crate::geometry::IntSize;

/// Nominal integer geometry constants for `p2a-layout` (never reads SVG files at runtime).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LayoutMetrics {
    pub service_body_w: i32,
    pub service_body_h: i32,
    pub actor_body_w: i32,
    pub actor_body_h: i32,
    pub card_min_w: i32,
    pub card_min_h: i32,
    pub label_font_size: i32,
    pub subtitle_font_size: i32,
    pub label_line_height: i32,
    pub label_max_width: i32,
    pub label_gap: i32,
    pub container_header_icon_h: i32,
    pub container_header_plain_h: i32,
    pub container_header_icon_size: i32,
    pub container_padding: i32,
    pub container_min_w: i32,
    pub container_min_h: i32,
    pub collapsed_min_w: i32,
    pub collapsed_body_h: i32,
    pub node_spacing: i32,
    pub layer_gap_base: i32,
    pub layer_gap_max: i32,
    pub component_gap: i32,
    pub page_margin: i32,
    pub clearance: i32,
    pub track_spacing: i32,
    pub annotation_default_w: i32,
    pub annotation_default_h: i32,
    pub card_mode: bool,
}

impl LayoutMetrics {
    pub const fn icon_defaults() -> Self {
        Self {
            service_body_w: 64,
            service_body_h: 64,
            actor_body_w: 48,
            actor_body_h: 48,
            card_min_w: 168,
            card_min_h: 72,
            label_font_size: 12,
            subtitle_font_size: 11,
            label_line_height: 16,
            label_max_width: 144,
            label_gap: 8,
            container_header_icon_h: 32,
            container_header_plain_h: 24,
            container_header_icon_size: 24,
            container_padding: 24,
            container_min_w: 160,
            container_min_h: 96,
            collapsed_min_w: 160,
            collapsed_body_h: 16,
            node_spacing: 32,
            layer_gap_base: 72,
            layer_gap_max: 240,
            component_gap: 48,
            page_margin: 24,
            clearance: 8,
            track_spacing: 8,
            annotation_default_w: 160,
            annotation_default_h: 48,
            card_mode: false,
        }
    }

    pub const fn card_defaults() -> Self {
        let mut m = Self::icon_defaults();
        m.card_mode = true;
        m.service_body_w = 168;
        m.service_body_h = 72;
        m.actor_body_w = 152;
        m.actor_body_h = 64;
        m
    }

    pub const fn for_display_mode(mode: NodeDisplayMode) -> Self {
        match mode {
            NodeDisplayMode::Icon => Self::icon_defaults(),
            NodeDisplayMode::Card => Self::card_defaults(),
        }
    }

    /// Nominal body rectangle size for a semantic node kind.
    pub fn default_node_body_size(&self, kind: &NodeKind) -> IntSize {
        match kind {
            NodeKind::Service | NodeKind::System | NodeKind::Database | NodeKind::Queue => {
                IntSize::new(self.service_body_w, self.service_body_h)
            }
            NodeKind::Resource
            | NodeKind::Actor
            | NodeKind::TrafficSource
            | NodeKind::ExternalSystem
            | NodeKind::Custom(_) => IntSize::new(self.actor_body_w, self.actor_body_h),
        }
    }

    pub fn header_height(&self, has_icon: bool) -> i32 {
        if has_icon {
            self.container_header_icon_h
        } else {
            self.container_header_plain_h
        }
    }
}

impl Default for LayoutMetrics {
    fn default() -> Self {
        Self::icon_defaults()
    }
}

/// Pure semantic table mapping `ContainerKind` to whether it displays a header group icon (H6, O6, O7).
///
/// Built from verified AWS Architecture Group Icons without any runtime dependency on `p2a-catalog`.
pub fn container_has_header_icon(container: &Container) -> bool {
    if container.icon_ref.is_some() {
        return true;
    }
    matches!(
        container.kind,
        ContainerKind::AwsCloud
            | ContainerKind::AwsAccount
            | ContainerKind::Region
            | ContainerKind::Vpc
            | ContainerKind::PublicSubnet
            | ContainerKind::PrivateSubnet
            | ContainerKind::AutoScalingGroup
            | ContainerKind::OnPremises
    )
}

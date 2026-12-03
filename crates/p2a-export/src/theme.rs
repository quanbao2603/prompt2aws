use p2a_schema::layout::ThemePreset;
use p2a_schema::{BorderStyle, ContainerKind};
use serde::{Deserialize, Serialize};

/// KindStyle carries a static-str reference into the owning Theme, so the helper
/// borrows `&self` with an explicit lifetime tied to the returned struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindStyle<'a> {
    pub stroke: &'static str,
    pub dash: Option<&'static str>,
    pub fill: &'static str,
    pub text: &'a str,
}

/// Complete deterministic visual theme for the pure SVG exporter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    pub preset: ThemePreset,
    pub background: String,
    pub node_label: String,
    pub node_subtitle: String,
    pub node_body_fill: String,
    pub node_body_stroke: String,
    pub actor_stroke: String,
    pub edge_stroke: String,
    pub edge_muted: String,
    pub edge_label: String,
    pub annotation_fill: String,
    pub annotation_stroke: String,
    pub annotation_text: String,
    pub fallback_badge_fill: String,
}

impl Theme {
    pub fn for_preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::AwsOfficial => Self {
                preset,
                background: "#FFFFFF".to_string(),
                node_label: "#16191F".to_string(),
                node_subtitle: "#5A6572".to_string(),
                node_body_fill: "#FFFFFF".to_string(),
                node_body_stroke: "#232F3E".to_string(),
                actor_stroke: "#232F3E".to_string(),
                edge_stroke: "#5A6572".to_string(),
                edge_muted: "#B4BCC6".to_string(),
                edge_label: "#16191F".to_string(),
                annotation_fill: "#FFF8E1".to_string(),
                annotation_stroke: "#D9A400".to_string(),
                annotation_text: "#4A3600".to_string(),
                fallback_badge_fill: "#E7EBF0".to_string(),
            },
            ThemePreset::MinimalBw => Self {
                preset,
                background: "#FFFFFF".to_string(),
                node_label: "#000000".to_string(),
                node_subtitle: "#444444".to_string(),
                node_body_fill: "#FFFFFF".to_string(),
                node_body_stroke: "#000000".to_string(),
                actor_stroke: "#000000".to_string(),
                edge_stroke: "#000000".to_string(),
                edge_muted: "#999999".to_string(),
                edge_label: "#000000".to_string(),
                annotation_fill: "#F5F5F5".to_string(),
                annotation_stroke: "#666666".to_string(),
                annotation_text: "#222222".to_string(),
                fallback_badge_fill: "#F0F0F0".to_string(),
            },
            ThemePreset::Dark => Self {
                preset,
                background: "#16191F".to_string(),
                node_label: "#F2F4F7".to_string(),
                node_subtitle: "#B4BCC6".to_string(),
                node_body_fill: "#232F3E".to_string(),
                node_body_stroke: "#B4BCC6".to_string(),
                actor_stroke: "#B4BCC6".to_string(),
                edge_stroke: "#B4BCC6".to_string(),
                edge_muted: "#6B7683".to_string(),
                edge_label: "#F2F4F7".to_string(),
                annotation_fill: "#2B2F36".to_string(),
                annotation_stroke: "#D9A400".to_string(),
                annotation_text: "#F3E3AE".to_string(),
                fallback_badge_fill: "#2F3A45".to_string(),
            },
        }
    }

    /// Per-kind stroke + dash defaults, indexed in `ContainerKind` order.
    fn kind_defaults(&self) -> [(&'static str, Option<&'static str>); 13] {
        match self.preset {
            ThemePreset::AwsOfficial => [
                ("#232F3E", None),
                ("#232F3E", Some("10 6")),
                ("#00A4A6", Some("6 4")),
                ("#8C4FFF", None),
                ("#147EBA", Some("6 4")),
                ("#7AA116", None),
                ("#00A4A6", None),
                ("#DD344C", Some("4 3")),
                ("#ED7100", Some("4 3")),
                ("#879196", Some("4 3")),
                ("#7D8998", Some("8 5")),
                ("#7D8998", Some("8 5")),
                ("#879196", Some("4 3")),
            ],
            ThemePreset::MinimalBw => [
                ("#000000", None),
                ("#000000", Some("10 6")),
                ("#000000", Some("6 4")),
                ("#000000", None),
                ("#000000", Some("6 4")),
                ("#000000", None),
                ("#000000", None),
                ("#000000", Some("4 3")),
                ("#000000", Some("4 3")),
                ("#666666", Some("4 3")),
                ("#666666", Some("8 5")),
                ("#666666", Some("8 5")),
                ("#666666", Some("4 3")),
            ],
            ThemePreset::Dark => [
                ("#B4BCC6", None),
                ("#B4BCC6", Some("10 6")),
                ("#4FD1D3", Some("6 4")),
                ("#B08CFF", None),
                ("#5BA7DB", Some("6 4")),
                ("#A8C94A", None),
                ("#4FD1D3", None),
                ("#F07282", Some("4 3")),
                ("#F5A45B", Some("4 3")),
                ("#98A2AE", Some("4 3")),
                ("#98A2AE", Some("8 5")),
                ("#98A2AE", Some("8 5")),
                ("#98A2AE", Some("4 3")),
            ],
        }
    }

    fn kind_index(kind: &ContainerKind) -> usize {
        match kind {
            ContainerKind::AwsCloud => 0,
            ContainerKind::AwsAccount => 1,
            ContainerKind::Region => 2,
            ContainerKind::Vpc => 3,
            ContainerKind::AvailabilityZone => 4,
            ContainerKind::PublicSubnet => 5,
            ContainerKind::PrivateSubnet => 6,
            ContainerKind::SecurityGroup => 7,
            ContainerKind::AutoScalingGroup => 8,
            ContainerKind::ComponentGroup => 9,
            ContainerKind::OnPremises => 10,
            ContainerKind::ExternalZone => 11,
            ContainerKind::Custom(_) => 12,
        }
    }

    /// Deterministic border styling per `ContainerKind`; an explicit `border_style`
    /// in the document always wins over the kind default.
    pub fn kind_style(
        &self,
        kind: &ContainerKind,
        border_style: Option<BorderStyle>,
    ) -> KindStyle<'_> {
        let defaults = self.kind_defaults();
        let (stroke, kind_dash) = defaults[Self::kind_index(kind)];
        let dash = match border_style {
            Some(BorderStyle::Dashed) => Some("6 4"),
            Some(BorderStyle::Solid) => None,
            None => kind_dash,
        };
        let fill = match self.preset {
            ThemePreset::Dark => "#1B2028",
            _ => "#FFFFFF",
        };
        KindStyle {
            stroke,
            dash,
            fill,
            text: self.node_label.as_str(),
        }
    }
}

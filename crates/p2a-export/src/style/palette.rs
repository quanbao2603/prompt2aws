//! Unified container, theme base, and annotation color palette (`S3-3`).
//!
//! Single Source of Truth shared by pure SVG export (`theme.rs`) and Draw.io `mxfile`
//! export (`drawio_export/cells.rs`) so container/annotation palettes are never duplicated.

use p2a_schema::layout::ThemePreset;
use p2a_schema::{AnnotationKind, ContainerKind};

/// Resolved annotation visual palette per `ThemePreset` and `AnnotationKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnnotationKindColors {
    pub fill: &'static str,
    pub stroke: &'static str,
    pub header_or_fold: &'static str,
    pub accent: &'static str,
    pub header_text: &'static str,
    pub body_text: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThemeBaseColors {
    pub background: &'static str,
    pub node_label: &'static str,
    pub node_subtitle: &'static str,
    pub node_body_fill: &'static str,
    pub node_body_stroke: &'static str,
    pub actor_stroke: &'static str,
    pub edge_stroke: &'static str,
    pub edge_muted: &'static str,
    pub edge_label: &'static str,
    pub annotation_fill: &'static str,
    pub annotation_stroke: &'static str,
    pub annotation_text: &'static str,
    pub fallback_badge_fill: &'static str,
}

const AWS_OFFICIAL_CONTAINERS: [(&str, Option<&str>); 13] = [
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
];

const MINIMAL_BW_CONTAINERS: [(&str, Option<&str>); 13] = [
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
];

const DARK_CONTAINERS: [(&str, Option<&str>); 13] = [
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
];

pub(crate) fn container_kind_index(kind: &ContainerKind) -> usize {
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

/// Returns `(stroke_hex, default_dasharray)` for `kind` under `preset`.
pub fn container_colors(
    preset: ThemePreset,
    kind: &ContainerKind,
) -> (&'static str, Option<&'static str>) {
    let idx = container_kind_index(kind);
    match preset {
        ThemePreset::AwsOfficial => AWS_OFFICIAL_CONTAINERS[idx],
        ThemePreset::MinimalBw => MINIMAL_BW_CONTAINERS[idx],
        ThemePreset::Dark => DARK_CONTAINERS[idx],
    }
}

/// Canonical Draw.io container stroke color derived from [`container_colors`] (`ThemePreset::AwsOfficial`).
pub fn drawio_container_stroke(kind: &ContainerKind) -> &'static str {
    container_colors(ThemePreset::AwsOfficial, kind).0
}

pub(crate) fn theme_base_colors(preset: ThemePreset) -> ThemeBaseColors {
    match preset {
        ThemePreset::AwsOfficial => ThemeBaseColors {
            background: "#FFFFFF",
            node_label: "#16191F",
            node_subtitle: "#5A6572",
            node_body_fill: "#FFFFFF",
            node_body_stroke: "#232F3E",
            actor_stroke: "#232F3E",
            edge_stroke: "#5A6572",
            edge_muted: "#B4BCC6",
            edge_label: "#16191F",
            annotation_fill: "#FFF8E1",
            annotation_stroke: "#D9A400",
            annotation_text: "#4A3600",
            fallback_badge_fill: "#E7EBF0",
        },
        ThemePreset::MinimalBw => ThemeBaseColors {
            background: "#FFFFFF",
            node_label: "#000000",
            node_subtitle: "#444444",
            node_body_fill: "#FFFFFF",
            node_body_stroke: "#000000",
            actor_stroke: "#000000",
            edge_stroke: "#000000",
            edge_muted: "#999999",
            edge_label: "#000000",
            annotation_fill: "#F5F5F5",
            annotation_stroke: "#666666",
            annotation_text: "#222222",
            fallback_badge_fill: "#F0F0F0",
        },
        ThemePreset::Dark => ThemeBaseColors {
            background: "#16191F",
            node_label: "#F2F4F7",
            node_subtitle: "#B4BCC6",
            node_body_fill: "#232F3E",
            node_body_stroke: "#B4BCC6",
            actor_stroke: "#B4BCC6",
            edge_stroke: "#B4BCC6",
            edge_muted: "#6B7683",
            edge_label: "#F2F4F7",
            annotation_fill: "#2B2F36",
            annotation_stroke: "#D9A400",
            annotation_text: "#F3E3AE",
            fallback_badge_fill: "#2F3A45",
        },
    }
}

pub(crate) fn container_header_bg(preset: ThemePreset) -> &'static str {
    match preset {
        ThemePreset::Dark => "#1B2028",
        ThemePreset::AwsOfficial | ThemePreset::MinimalBw => "#FFFFFF",
    }
}

/// Returns the deterministic annotation visual palette for `(preset, kind)`.
pub fn annotation_kind_colors(preset: ThemePreset, kind: AnnotationKind) -> AnnotationKindColors {
    match (preset, kind) {
        (ThemePreset::AwsOfficial, AnnotationKind::Note) => AnnotationKindColors {
            fill: "#FFF8E1",
            stroke: "#D9A400",
            header_or_fold: "#FDE68A",
            accent: "#D9A400",
            header_text: "#4A3600",
            body_text: "#4A3600",
        },
        (ThemePreset::AwsOfficial, AnnotationKind::Callout) => AnnotationKindColors {
            fill: "#EFF6FF",
            stroke: "#93C5FD",
            header_or_fold: "#DBEAFE",
            accent: "#0972D3",
            header_text: "#0972D3",
            body_text: "#16191F",
        },
        (ThemePreset::AwsOfficial, AnnotationKind::Legend) => AnnotationKindColors {
            fill: "#FFFFFF",
            stroke: "#7D8998",
            header_or_fold: "#F3F6FA",
            accent: "#7D8998",
            header_text: "#16191F",
            body_text: "#16191F",
        },
        (ThemePreset::MinimalBw, AnnotationKind::Note) => AnnotationKindColors {
            fill: "#F5F5F5",
            stroke: "#555555",
            header_or_fold: "#E0E0E0",
            accent: "#555555",
            header_text: "#000000",
            body_text: "#000000",
        },
        (ThemePreset::MinimalBw, AnnotationKind::Callout) => AnnotationKindColors {
            fill: "#FFFFFF",
            stroke: "#000000",
            header_or_fold: "#F0F0F0",
            accent: "#000000",
            header_text: "#000000",
            body_text: "#000000",
        },
        (ThemePreset::MinimalBw, AnnotationKind::Legend) => AnnotationKindColors {
            fill: "#FFFFFF",
            stroke: "#000000",
            header_or_fold: "#F0F0F0",
            accent: "#000000",
            header_text: "#000000",
            body_text: "#000000",
        },
        (ThemePreset::Dark, AnnotationKind::Note) => AnnotationKindColors {
            fill: "#2B2F36",
            stroke: "#D9A400",
            header_or_fold: "#3D3A26",
            accent: "#D9A400",
            header_text: "#F3E3AE",
            body_text: "#F3E3AE",
        },
        (ThemePreset::Dark, AnnotationKind::Callout) => AnnotationKindColors {
            fill: "#1E293B",
            stroke: "#3B82F6",
            header_or_fold: "#1E3A5F",
            accent: "#F59E0B",
            header_text: "#F59E0B",
            body_text: "#F2F4F7",
        },
        (ThemePreset::Dark, AnnotationKind::Legend) => AnnotationKindColors {
            fill: "#1F242D",
            stroke: "#6B7683",
            header_or_fold: "#28303D",
            accent: "#6B7683",
            header_text: "#F2F4F7",
            body_text: "#E2E8F0",
        },
    }
}

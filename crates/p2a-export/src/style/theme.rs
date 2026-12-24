//! Deterministic theme tokens for pure SVG export (delegates color tables to [`super::palette`]).

use p2a_schema::layout::ThemePreset;
use p2a_schema::{AnnotationKind, BorderStyle, ContainerKind};
use serde::{Deserialize, Serialize};

pub use crate::style::palette::AnnotationKindColors;
use crate::style::palette::{
    annotation_kind_colors, container_colors, container_header_bg, theme_base_colors,
};

/// Styling properties resolved for one container kind inside the diagram.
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
    /// Constructs a deterministic theme for the given preset backed by [`crate::palette`].
    pub fn for_preset(preset: ThemePreset) -> Self {
        let base = theme_base_colors(preset);
        Self {
            preset,
            background: base.background.to_string(),
            node_label: base.node_label.to_string(),
            node_subtitle: base.node_subtitle.to_string(),
            node_body_fill: base.node_body_fill.to_string(),
            node_body_stroke: base.node_body_stroke.to_string(),
            actor_stroke: base.actor_stroke.to_string(),
            edge_stroke: base.edge_stroke.to_string(),
            edge_muted: base.edge_muted.to_string(),
            edge_label: base.edge_label.to_string(),
            annotation_fill: base.annotation_fill.to_string(),
            annotation_stroke: base.annotation_stroke.to_string(),
            annotation_text: base.annotation_text.to_string(),
            fallback_badge_fill: base.fallback_badge_fill.to_string(),
        }
    }

    /// Deterministic border styling per `ContainerKind`; an explicit `border_style`
    /// in the document always wins over the kind default.
    pub fn kind_style(
        &self,
        kind: &ContainerKind,
        border_style: Option<BorderStyle>,
    ) -> KindStyle<'_> {
        let (stroke, kind_dash) = container_colors(self.preset, kind);
        let dash = match border_style {
            Some(BorderStyle::Dashed) => Some("6 4"),
            Some(BorderStyle::Solid) => None,
            None => kind_dash,
        };
        KindStyle {
            stroke,
            dash,
            fill: container_header_bg(self.preset),
            text: self.node_label.as_str(),
        }
    }

    /// Deterministic SVG colors for [`AnnotationKind`] across all supported [`ThemePreset`]s.
    pub fn annotation_kind_colors(&self, kind: AnnotationKind) -> AnnotationKindColors {
        annotation_kind_colors(self.preset, kind)
    }
}

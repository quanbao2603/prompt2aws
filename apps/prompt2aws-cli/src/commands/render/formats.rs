//! CLI argument enums and conversions for `render` export formats, routing styles, and themes.

use clap::ValueEnum;
use p2a_application::{CanonicalExportFormat, ExportFormat};
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliExportFormat {
    Svg,
    Png,
    Drawio,
    #[value(name = "drawio-multipage")]
    DrawioMultipage,
    Mermaid,
    Yaml,
    Json,
    #[value(name = "svg-zip")]
    SvgZip,
    #[value(name = "png-zip")]
    PngZip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum EdgeRoutingArg {
    Orthogonal,
    #[value(name = "smooth-step", alias = "smooth_step")]
    SmoothStep,
    Bezier,
    Straight,
}

impl From<EdgeRoutingArg> for EdgeRoutingStyle {
    fn from(value: EdgeRoutingArg) -> Self {
        match value {
            EdgeRoutingArg::Orthogonal => Self::Orthogonal,
            EdgeRoutingArg::SmoothStep => Self::SmoothStep,
            EdgeRoutingArg::Bezier => Self::Bezier,
            EdgeRoutingArg::Straight => Self::Straight,
        }
    }
}

impl CliExportFormat {
    pub(super) fn as_single_page(self) -> Option<ExportFormat> {
        match self {
            Self::Svg => Some(ExportFormat::Svg),
            Self::Png => Some(ExportFormat::Png),
            Self::Drawio => Some(ExportFormat::Drawio),
            Self::Mermaid => Some(ExportFormat::Mermaid),
            Self::DrawioMultipage | Self::Yaml | Self::Json | Self::SvgZip | Self::PngZip => None,
        }
    }

    pub(super) fn as_canonical_doc(self) -> Option<CanonicalExportFormat> {
        match self {
            Self::DrawioMultipage => Some(CanonicalExportFormat::DrawioMultipage),
            Self::Yaml => Some(CanonicalExportFormat::Yaml),
            Self::Json => Some(CanonicalExportFormat::Json),
            _ => None,
        }
    }

    pub(super) fn as_zip_bundle(self) -> Option<(&'static str, ExportFormat, &'static str)> {
        match self {
            Self::SvgZip => Some(("svg-zip", ExportFormat::Svg, "svg")),
            Self::PngZip => Some(("png-zip", ExportFormat::Png, "png")),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ThemePresetArg {
    AwsOfficial,
    MinimalBw,
    Dark,
}

impl From<ThemePresetArg> for ThemePreset {
    fn from(value: ThemePresetArg) -> Self {
        match value {
            ThemePresetArg::AwsOfficial => Self::AwsOfficial,
            ThemePresetArg::MinimalBw => Self::MinimalBw,
            ThemePresetArg::Dark => Self::Dark,
        }
    }
}

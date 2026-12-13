//! CLI argument enums and conversions for `render` export formats, routing styles, and themes.

use clap::ValueEnum;
use p2a_application::{CanonicalExportFormat, ExportFormat};
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliExportFormat {
    Svg,
    Png,
    /// Draw.io XML single-page export (`.drawio` / `.drawio.xml`).
    #[value(alias = "drawio-xml")]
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

impl EdgeRoutingArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Orthogonal => "orthogonal",
            Self::SmoothStep => "smooth_step",
            Self::Bezier => "bezier",
            Self::Straight => "straight",
        }
    }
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
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Drawio => "drawio",
            Self::DrawioMultipage => "drawio_multipage",
            Self::Mermaid => "mermaid",
            Self::Yaml => "yaml",
            Self::Json => "json",
            Self::SvgZip => "svg-zip",
            Self::PngZip => "png-zip",
        }
    }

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

impl ThemePresetArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AwsOfficial => "aws_official",
            Self::MinimalBw => "minimal_bw",
            Self::Dark => "dark",
        }
    }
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

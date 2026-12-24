//! CLI argument enums and conversions for `render` export formats, routing styles, and themes.

use clap::ValueEnum;
use p2a_application::{CanonicalExportFormat, ExportFormat, RenderExportFacade};
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};

use crate::commands::CliFailure;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliExportFormat {
    Svg,
    Png,
    Pdf,
    /// Draw.io XML single-page export (`.drawio` / `.drawio.xml`).
    #[value(alias = "drawio-xml")]
    Drawio,
    #[value(name = "drawio-multipage")]
    DrawioMultipage,
    #[value(name = "pdf-multipage")]
    PdfMultipage,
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

    pub fn parse_with_facade(self) -> Result<EdgeRoutingStyle, CliFailure> {
        RenderExportFacade::parse_edge_routing(Some(self.as_str()))
            .map_err(|err| CliFailure::from_application_error(&err))
    }
}

impl CliExportFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Pdf => "pdf",
            Self::Drawio => "drawio",
            Self::DrawioMultipage => "drawio_multipage",
            Self::PdfMultipage => "pdf_multipage",
            Self::Mermaid => "mermaid",
            Self::Yaml => "yaml",
            Self::Json => "json",
            Self::SvgZip => "svg-zip",
            Self::PngZip => "png-zip",
        }
    }

    pub(crate) fn as_single_page(self) -> Option<ExportFormat> {
        match self {
            Self::Svg => Some(ExportFormat::Svg),
            Self::Png => Some(ExportFormat::Png),
            Self::Pdf => Some(ExportFormat::Pdf),
            Self::Drawio => Some(ExportFormat::Drawio),
            Self::Mermaid => Some(ExportFormat::Mermaid),
            Self::DrawioMultipage
            | Self::PdfMultipage
            | Self::Yaml
            | Self::Json
            | Self::SvgZip
            | Self::PngZip => None,
        }
    }

    pub(crate) fn as_canonical_doc(self) -> Option<CanonicalExportFormat> {
        match self {
            Self::DrawioMultipage => Some(CanonicalExportFormat::DrawioMultipage),
            Self::PdfMultipage => Some(CanonicalExportFormat::PdfMultipage),
            Self::Yaml => Some(CanonicalExportFormat::Yaml),
            Self::Json => Some(CanonicalExportFormat::Json),
            _ => None,
        }
    }

    pub(crate) fn as_zip_bundle(self) -> Option<(&'static str, ExportFormat, &'static str)> {
        match self {
            Self::SvgZip => Some(("svg-zip", ExportFormat::Svg, "svg")),
            Self::PngZip => Some(("png-zip", ExportFormat::Png, "png")),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ThemePresetArg {
    #[value(alias = "default")]
    AwsOfficial,
    #[value(alias = "minimal-bw")]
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

    pub fn parse_with_facade(self) -> Result<ThemePreset, CliFailure> {
        RenderExportFacade::parse_theme(Some(self.as_str()))
            .map_err(|err| CliFailure::from_application_error(&err))
    }
}

//! Typed closed-set parameter enums for MCP tool input schemas (`M-P1-1`).
//!
//! Each enum emits a canonical JSON Schema `"enum"` via `schemars::JsonSchema` while accepting
//! backward-compatible case and dash/underscore aliases in `Deserialize`.

use p2a_application::IacTargetFormat;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::FlowDirection;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

pub(super) fn deser_normalized_str<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    Ok(raw.trim().to_ascii_lowercase())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TopologySectionArg {
    Summary,
    Containers,
    Nodes,
    Edges,
    Annotations,
}

impl TopologySectionArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Containers => "containers",
            Self::Nodes => "nodes",
            Self::Edges => "edges",
            Self::Annotations => "annotations",
        }
    }
}

impl<'de> Deserialize<'de> for TopologySectionArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "summary" => Ok(Self::Summary),
            "containers" => Ok(Self::Containers),
            "nodes" => Ok(Self::Nodes),
            "edges" => Ok(Self::Edges),
            "annotations" => Ok(Self::Annotations),
            other => Err(serde::de::Error::custom(format!(
                "unknown section '{other}'; expected one of summary, containers, nodes, edges, annotations"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormatArg {
    Svg,
    Png,
    Pdf,
    Drawio,
    DrawioXml,
    Mermaid,
    Yaml,
    Json,
    DrawioMultipage,
    PdfMultipage,
    Sarif,
    SvgZip,
    PngZip,
}

impl ExportFormatArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Pdf => "pdf",
            Self::Drawio => "drawio",
            Self::DrawioXml => "drawio_xml",
            Self::Mermaid => "mermaid",
            Self::Yaml => "yaml",
            Self::Json => "json",
            Self::DrawioMultipage => "drawio_multipage",
            Self::PdfMultipage => "pdf_multipage",
            Self::Sarif => "sarif",
            Self::SvgZip => "svg_zip",
            Self::PngZip => "png_zip",
        }
    }
}

impl<'de> Deserialize<'de> for ExportFormatArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "svg" => Ok(Self::Svg),
            "png" => Ok(Self::Png),
            "pdf" => Ok(Self::Pdf),
            "drawio" => Ok(Self::Drawio),
            "drawio_xml" | "drawio-xml" => Ok(Self::DrawioXml),
            "mermaid" => Ok(Self::Mermaid),
            "yaml" => Ok(Self::Yaml),
            "json" => Ok(Self::Json),
            "drawio_multipage" | "drawio-multipage" => Ok(Self::DrawioMultipage),
            "pdf_multipage" | "pdf-multipage" => Ok(Self::PdfMultipage),
            "sarif" => Ok(Self::Sarif),
            "svg_zip" | "svg-zip" => Ok(Self::SvgZip),
            "png_zip" | "png-zip" => Ok(Self::PngZip),
            other => Err(serde::de::Error::custom(format!(
                "unsupported export format '{other}'; expected svg, png, pdf, drawio, drawio_xml, mermaid, yaml, json, drawio_multipage, pdf_multipage, sarif, svg_zip, or png_zip"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThemePresetArg {
    AwsOfficial,
    MinimalBw,
    Dark,
}

impl ThemePresetArg {
    pub const fn into_preset(self) -> ThemePreset {
        match self {
            Self::AwsOfficial => ThemePreset::AwsOfficial,
            Self::MinimalBw => ThemePreset::MinimalBw,
            Self::Dark => ThemePreset::Dark,
        }
    }
}

impl<'de> Deserialize<'de> for ThemePresetArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "aws_official" | "aws-official" | "default" => Ok(Self::AwsOfficial),
            "minimal_bw" | "minimal-bw" => Ok(Self::MinimalBw),
            "dark" => Ok(Self::Dark),
            other => Err(serde::de::Error::custom(format!(
                "unknown theme '{other}'; expected aws_official, minimal_bw, or dark"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EdgeRoutingArg {
    Orthogonal,
    SmoothStep,
    Bezier,
    Straight,
}

impl EdgeRoutingArg {
    pub const fn into_style(self) -> EdgeRoutingStyle {
        match self {
            Self::Orthogonal => EdgeRoutingStyle::Orthogonal,
            Self::SmoothStep => EdgeRoutingStyle::SmoothStep,
            Self::Bezier => EdgeRoutingStyle::Bezier,
            Self::Straight => EdgeRoutingStyle::Straight,
        }
    }
}

impl<'de> Deserialize<'de> for EdgeRoutingArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "orthogonal" => Ok(Self::Orthogonal),
            "smooth_step" | "smooth-step" => Ok(Self::SmoothStep),
            "bezier" => Ok(Self::Bezier),
            "straight" => Ok(Self::Straight),
            other => Err(serde::de::Error::custom(format!(
                "unknown edge_routing '{other}'; expected orthogonal, smooth_step, bezier, or straight"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IacFormatArg {
    Terraform,
    Cloudformation,
    Cdk,
}

impl IacFormatArg {
    pub const fn into_target_format(self) -> IacTargetFormat {
        match self {
            Self::Terraform => IacTargetFormat::Terraform,
            Self::Cloudformation => IacTargetFormat::CloudFormation,
            Self::Cdk => IacTargetFormat::CdkTypeScript,
        }
    }
}

impl<'de> Deserialize<'de> for IacFormatArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "terraform" | "hcl" => Ok(Self::Terraform),
            "cloudformation" | "cfn" => Ok(Self::Cloudformation),
            "cdk" | "cdk_typescript" | "cdk-typescript" => Ok(Self::Cdk),
            other => Err(serde::de::Error::custom(format!(
                "unsupported IaC target format '{other}'; expected terraform, cloudformation, or cdk"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpecModeArg {
    Auto,
    Standard,
    SinglePage,
    MultiPage,
}

impl SpecModeArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Standard => "standard",
            Self::SinglePage => "single_page",
            Self::MultiPage => "multi_page",
        }
    }
}

impl<'de> Deserialize<'de> for SpecModeArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "auto" => Ok(Self::Auto),
            "standard" => Ok(Self::Standard),
            "single_page" | "single-page" => Ok(Self::SinglePage),
            "multi_page" | "multi-page" => Ok(Self::MultiPage),
            other => Err(serde::de::Error::custom(format!(
                "unknown spec_mode '{other}'; expected auto, standard, single_page, or multi_page"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageActionArg {
    Add,
    Rename,
    Delete,
}

impl PageActionArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Rename => "rename",
            Self::Delete => "delete",
        }
    }
}

impl<'de> Deserialize<'de> for PageActionArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "add" => Ok(Self::Add),
            "rename" => Ok(Self::Rename),
            "delete" => Ok(Self::Delete),
            other => Err(serde::de::Error::custom(format!(
                "unsupported page action '{other}'; expected add, rename, or delete"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum FlowDirectionArg {
    Lr,
    Tb,
    Rl,
    Bt,
}

impl FlowDirectionArg {
    pub const fn into_direction(self) -> FlowDirection {
        match self {
            Self::Lr => FlowDirection::Lr,
            Self::Tb => FlowDirection::Tb,
            Self::Rl => FlowDirection::Rl,
            Self::Bt => FlowDirection::Bt,
        }
    }
}

impl<'de> Deserialize<'de> for FlowDirectionArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "lr" => Ok(Self::Lr),
            "tb" => Ok(Self::Tb),
            "rl" => Ok(Self::Rl),
            "bt" => Ok(Self::Bt),
            other => Err(serde::de::Error::custom(format!(
                "unsupported direction '{other}'; expected LR, TB, RL, or BT"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DiscoveryTargetArg {
    Mock,
    Ministack,
    MinistackLive,
    AwsLive,
}

impl DiscoveryTargetArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mock => "mock",
            Self::Ministack => "ministack",
            Self::MinistackLive => "ministack-live",
            Self::AwsLive => "aws-live",
        }
    }
}

impl<'de> Deserialize<'de> for DiscoveryTargetArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "mock" => Ok(Self::Mock),
            "ministack" => Ok(Self::Ministack),
            "ministack-live" | "ministack_live" => Ok(Self::MinistackLive),
            "aws-live" | "aws_live" => Ok(Self::AwsLive),
            other => Err(serde::de::Error::custom(format!(
                "unsupported discovery target '{other}'; expected mock, ministack, ministack-live, or aws-live"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IacSourceKindArg {
    Terraform,
    Tfjson,
}

impl IacSourceKindArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terraform => "terraform",
            Self::Tfjson => "tfjson",
        }
    }
}

impl<'de> Deserialize<'de> for IacSourceKindArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "terraform" | "hcl" | "terraform_hcl" => Ok(Self::Terraform),
            "tfjson" | "tf_json" | "terraform_json" => Ok(Self::Tfjson),
            other => Err(serde::de::Error::custom(format!(
                "unsupported IaC source_kind '{other}'; expected terraform or tfjson"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocumentFormatArg {
    Yaml,
    Json,
}

impl DocumentFormatArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Yaml => "yaml",
            Self::Json => "json",
        }
    }
}

impl<'de> Deserialize<'de> for DocumentFormatArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "yaml" | "yml" => Ok(Self::Yaml),
            "json" => Ok(Self::Json),
            other => Err(serde::de::Error::custom(format!(
                "unsupported document format '{other}'; expected yaml or json"
            ))),
        }
    }
}

pub use super::enums_ext::{
    CompareSourceKindArg, DriftDirectionArg, DriftPolicyArg, ProposalKindFilterArg,
    ProposalStatusFilterArg,
};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::Severity;

/// Auxiliary projection/cache storage for external diagram formats.
/// Projections are never the canonical semantic source of truth.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PageProjections {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawio: Option<DrawioProjection>,
}

impl PageProjections {
    pub fn is_empty(&self) -> bool {
        self.drawio.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrawioCompression {
    PlainXml,
    DeflateBase64,
    Unknown,
}

/// Fidelity report emitted when importing or exporting an external projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ExportFidelity {
    Lossless,
    Lossy,
    OpaquePreserved,
}

/// Preserved Draw.io metadata, warnings, opaque cells, and raw unparsed pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DrawioProjection {
    pub format: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_version: Option<String>,

    pub projection_schema_version: u32,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_fingerprint: Option<String>,

    pub compression: DrawioCompression,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fidelity: Option<ExportFidelity>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ProjectionWarning>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opaque_cells: Vec<OpaqueCell>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opaque_pages: Vec<OpaquePage>,
}

/// Structured conversion warning emitted during projection import/export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionWarning {
    pub code: String,
    pub severity: Severity,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_id: Option<String>,

    pub message: String,
}

/// Individual Draw.io XML cell preserved verbatim when not mapped to canonical topology.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpaqueCell {
    pub cell_id: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_cell_id: Option<String>,

    pub raw_xml: String,
}

/// Whole Draw.io page payload preserved when compressed or otherwise unparseable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpaquePage {
    pub page_id: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_payload: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

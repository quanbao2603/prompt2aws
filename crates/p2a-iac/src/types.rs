//! Public data types for IaC bundle generation, multi-format import, and diagnostics.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct IacWarning {
    pub code: String,
    pub element_id: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacProvenance {
    pub generator_version: String,
    pub document_id: String,
    pub document_revision: u64,
    pub page_id: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub catalog_content_hash: String,
}

/// Target Infrastructure-as-Code output format for [`crate::generate_iac_bundle`] and [`crate::IacRegistry`].
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IacTargetFormat {
    #[default]
    Terraform,
    CloudFormation,
    CdkTypeScript,
}

/// Source Infrastructure-as-Code format kind supported by [`crate::IacFormatImporter`] and [`crate::IacRegistry`].
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IacSourceKind {
    TerraformHcl,
    TerraformJson,
    CloudFormation,
}

impl IacSourceKind {
    /// Stable snake_case identifier for this source format.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::TerraformHcl => "terraform_hcl",
            Self::TerraformJson => "terraform_json",
            Self::CloudFormation => "cloudformation",
        }
    }
}

/// Single in-memory Infrastructure-as-Code source file passed to [`crate::IacFormatImporter`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacSourceFile {
    pub path: String,
    pub content: String,
}

impl IacSourceFile {
    /// Constructs a new [`IacSourceFile`] from a relative path and source contents.
    pub fn new(path: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            content: content.into(),
        }
    }
}

/// Deterministic offline IaC preview bundle (always `requires_approval = true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacBundle {
    pub provenance: IacProvenance,
    pub files: BTreeMap<String, String>,
    pub mapped_resources: Vec<String>,
    pub unmapped_ids: Vec<String>,
    pub warnings: Vec<IacWarning>,
    pub requires_approval: bool,
}

/// Transitional alias kept for downstream crates until Wave S3-B/S4 updates all `TerraformBundle` call sites.
pub type TerraformBundle = IacBundle;

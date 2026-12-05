//! Public data types for Terraform bundle generation and IaC diagnostics.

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

/// Deterministic Terraform HCL preview bundle (always `requires_approval = true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerraformBundle {
    pub provenance: IacProvenance,
    pub files: BTreeMap<String, String>,
    pub mapped_resources: Vec<String>,
    pub unmapped_ids: Vec<String>,
    pub warnings: Vec<IacWarning>,
    pub requires_approval: bool,
}

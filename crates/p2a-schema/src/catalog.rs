use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{AwsScope, CatalogEntryKind};

/// Canonical AWS service/resource icon catalog identifier.
pub const AWS_CATALOG_ID: &str = "aws-icons";

/// Legacy AWS catalog identifiers accepted for backward-compatible migration and validation.
pub const LEGACY_AWS_CATALOG_IDS: &[&str] = &["aws-official"];

/// Returns `true` when `id` refers to the canonical AWS catalog or a known legacy alias.
pub fn is_aws_catalog_id(id: &str) -> bool {
    id == AWS_CATALOG_ID || LEGACY_AWS_CATALOG_IDS.contains(&id)
}

/// Returns `true` when `id` is a deprecated legacy AWS catalog alias that should be migrated
/// to [`AWS_CATALOG_ID`].
pub fn is_legacy_aws_catalog_id(id: &str) -> bool {
    LEGACY_AWS_CATALOG_IDS.contains(&id)
}

/// Contract for `catalog.generated.json` (100% auto-generated from AWS icon archives).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GeneratedCatalog {
    pub schema_version: u32,
    pub source: CatalogSource,
    pub content_hash: String,
    pub counts: CatalogCounts,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<CatalogCategory>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub icons: Vec<CatalogIconEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogSource {
    pub page_url: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_url: Option<String>,

    pub archive_sha256: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieved_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogCounts {
    pub categories: usize,
    pub services: usize,
    pub resources: usize,
    pub groups: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogCategory {
    pub slug: String,
    pub name: String,
}

/// Canonical icon entry in `catalog.generated.json`.
/// `service_entry_id` is nullable so unmapped resources are preserved and still renderable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogIconEntry {
    pub id: String,
    pub kind: CatalogEntryKind,
    pub name: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,

    pub slug: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_entry_id: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aka: Option<String>,

    pub asset: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_dark: Option<String>,
}

/// Contract for `rules.curated.yaml` (human-curated AWS semantic rules separated from generated catalog).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CuratedRulesDocument {
    pub schema_version: u32,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, CuratedServiceRule>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, String>,
}

/// Capability matrix per AWS service (per AGENTS.md §8 & schema-dsl-spec.md §9.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CapabilityMatrix {
    pub can_discover: bool,
    pub can_render: bool,
    pub can_deploy: bool,
    pub can_destroy: bool,
    pub can_read_logs: bool,
    pub can_price: bool,
    pub supports_local: bool,
    pub requires_approval: bool,
}

/// Human-curated rule attached to a catalog `entry_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CuratedServiceRule {
    pub scope: AwsScope,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_parent_kinds: Vec<String>,

    /// Parent kinds that are contextually valid (e.g. Regional service accessed via VPC Endpoint
    /// inside a subnet) and emit a contextual warning rather than a hard error.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contextual_parent_kinds: Vec<String>,

    /// Parent kinds that are strictly forbidden for this service (hard validation error).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_parent_kinds: Vec<String>,

    #[serde(default)]
    pub capabilities: CapabilityMatrix,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawio_shape: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terraform_resource: Option<String>,

    /// Canonical semantic classification tags (e.g. `database`, `stateful`, `storage`, `compute`,
    /// `ingress`, `edge`, `queue`, `async`, `governance`, `auth`, `private-egress`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub semantic_tags: Vec<String>,

    /// Concise display label for UI pickers and tooltips (e.g. `"S3"`, `"Lambda"`, `"Secrets Mgr"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_label: Option<String>,

    /// Crisp 1-line human-readable description of the AWS service or resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Canonical service metadata view combining catalog identity with curated semantic metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogServiceMetadata {
    pub entry_id: String,
    pub slug: String,
    pub name: String,
    pub scope: AwsScope,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_label: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub semantic_tags: Vec<String>,
}

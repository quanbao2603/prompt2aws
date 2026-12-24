use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::layout::LayoutOverrides;
use crate::model::topology::{Annotation, Container, Edge, Node};
use crate::profiles::DocumentProfiles;
use crate::projection::PageProjections;
use crate::{CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

pub use crate::primitives::{
    AwsRefSource, AwsResourceRef, AwsScope, CatalogEntryKind, CatalogRef, FlowDirection, IconRef,
};

pub fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

pub fn default_spec_revision() -> String {
    CURRENT_SPEC_REVISION.to_string()
}

pub fn default_flow_direction() -> FlowDirection {
    FlowDirection::Lr
}

/// Canonical root architecture document (`.p2a.yaml` / `.p2a.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArchitectureDocument {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,

    #[serde(default = "default_spec_revision")]
    pub spec_revision: String,

    #[serde(default)]
    pub document_revision: u64,

    pub meta: DocumentMeta,

    pub pages: Vec<ArchitecturePage>,

    #[serde(default, skip_serializing_if = "DocumentProfiles::is_empty")]
    pub profiles: DocumentProfiles,

    /// Namespaced extensions (`x-<owner>`). Preserved on round-trip.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

/// Project-level identity, provenance, and non-secret defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentMeta {
    pub id: String,
    pub title: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_region: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_account_alias: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_ref: Option<CatalogSnapshotRef>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// Snapshot provenance of the catalog used to resolve icons and rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogSnapshotRef {
    pub catalog_id: String,
    pub schema_version: u32,
    pub content_hash: String,
}

/// Single architecture view/page inside a multi-page document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArchitecturePage {
    pub id: String,
    pub name: String,

    #[serde(default = "default_flow_direction")]
    pub direction: FlowDirection,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,

    pub topology: Topology,

    #[serde(default, skip_serializing_if = "LayoutOverrides::is_empty")]
    pub layout_overrides: LayoutOverrides,

    #[serde(default, skip_serializing_if = "PageProjections::is_empty")]
    pub projections: PageProjections,
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Canonical semantic architecture graph (strictly free of layout coordinates).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Topology {
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub containers: Vec<Container>,

    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub nodes: Vec<Node>,

    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub edges: Vec<Edge>,

    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub annotations: Vec<Annotation>,
}

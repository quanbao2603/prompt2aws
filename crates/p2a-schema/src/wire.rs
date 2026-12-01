use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::canonical::fingerprint_topology;
use crate::error::{error_codes, SchemaError, ValidationIssue};
use crate::model::{ArchitectureDocument, Topology};
use crate::patch::TopologyPatch;

pub const CURRENT_AI_WIRE_VERSION: u32 = 1;

const FORBIDDEN_AI_RESPONSE_KEYS: &[&str] = &[
    "x",
    "y",
    "w",
    "h",
    "width",
    "height",
    "waypoints",
    "source_port",
    "target_port",
    "layout_overrides",
    "raw_xml",
];

/// Compact catalog hint sent to AI providers (never raw SVG or full repo dumps).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogHint {
    pub entry_id: String,
    pub name: String,
    pub slug: String,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// Active canvas selection passed as context to AI for targeted edits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AiSelection {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub container_ids: Vec<String>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub node_ids: Vec<String>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge_ids: Vec<String>,
}

/// Minimal semantic payload sent to AI providers (`layout_overrides`, raw `projections`,
/// secrets, and runtime metrics are strictly excluded).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AiWireRequest {
    pub wire_version: u32,
    pub request_id: String,
    pub document_id: String,
    pub page_id: String,
    pub document_revision: u64,
    pub base_topology_fingerprint: String,
    pub topology: Topology,

    #[serde(default, skip_serializing_if = "is_selection_empty")]
    pub selection: AiSelection,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub catalog_hints: Vec<CatalogHint>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validation_errors: Vec<ValidationIssue>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_operations: Vec<String>,
}

fn is_selection_empty(sel: &AiSelection) -> bool {
    sel.container_ids.is_empty() && sel.node_ids.is_empty() && sel.edge_ids.is_empty()
}

/// Builds a strictly scoped `AiWireRequest` for a target page without leaking layout or raw XML.
pub fn build_ai_wire_request(
    doc: &ArchitectureDocument,
    page_id: &str,
    request_id: impl Into<String>,
    selection: AiSelection,
    catalog_hints: Vec<CatalogHint>,
    validation_errors: Vec<ValidationIssue>,
) -> Result<AiWireRequest, SchemaError> {
    let page =
        doc.pages
            .iter()
            .find(|p| p.id == page_id)
            .ok_or_else(|| SchemaError::PatchRejected {
                code: error_codes::PATCH_TARGET_PAGE_NOT_FOUND,
                message: format!("page '{page_id}' not found in document"),
            })?;

    let base_topology_fingerprint = fingerprint_topology(doc)?;

    Ok(AiWireRequest {
        wire_version: CURRENT_AI_WIRE_VERSION,
        request_id: request_id.into(),
        document_id: doc.meta.id.clone(),
        page_id: page.id.clone(),
        document_revision: doc.document_revision,
        base_topology_fingerprint,
        topology: page.topology.clone(),
        selection,
        catalog_hints,
        validation_errors,
        allowed_operations: vec![
            "add_container".to_string(),
            "update_container".to_string(),
            "delete_container".to_string(),
            "add_node".to_string(),
            "update_node".to_string(),
            "delete_node".to_string(),
            "move_node_parent".to_string(),
            "add_edge".to_string(),
            "update_edge".to_string(),
            "delete_edge".to_string(),
            "add_annotation".to_string(),
            "update_annotation".to_string(),
            "delete_annotation".to_string(),
        ],
    })
}

/// Parses and enforces contract boundaries on an AI JSON response.
/// Rejects raw Draw.io XML, coordinate/waypoint keys, or `layout` patches.
pub fn parse_ai_wire_response(raw_json: &str) -> Result<TopologyPatch, SchemaError> {
    let trimmed = raw_json.trim();
    if trimmed.contains("<mxCell")
        || trimmed.contains("<mxfile")
        || trimmed.contains("<mxGraphModel")
    {
        return Err(SchemaError::PatchRejected {
            code: error_codes::WIRE_FORBIDDEN_CONTENT,
            message: "AI response contains raw Draw.io XML, which is forbidden by contract"
                .to_string(),
        });
    }

    let value: Value = serde_json::from_str(trimmed).map_err(|err| SchemaError::Parse {
        code: error_codes::PARSE_JSON_FAILED,
        message: err.to_string(),
    })?;

    if let Some(forbidden_path) = find_forbidden_wire_key(&value, "$") {
        return Err(SchemaError::PatchRejected {
            code: error_codes::WIRE_FORBIDDEN_CONTENT,
            message: format!(
                "AI response contains forbidden layout/XML field at '{forbidden_path}'"
            ),
        });
    }

    let patch: TopologyPatch =
        serde_json::from_value(value).map_err(|err| SchemaError::PatchRejected {
            code: error_codes::WIRE_FORBIDDEN_CONTENT,
            message: err.to_string(),
        })?;

    if patch.patch_kind != "topology" {
        return Err(SchemaError::PatchRejected {
            code: error_codes::WIRE_FORBIDDEN_CONTENT,
            message: format!(
                "AI response must emit patch_kind='topology', got '{}'",
                patch.patch_kind
            ),
        });
    }

    Ok(patch)
}

fn find_forbidden_wire_key(value: &Value, path: &str) -> Option<String> {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let child_path = format!("{path}.{k}");
                if FORBIDDEN_AI_RESPONSE_KEYS.contains(&k.as_str()) {
                    return Some(child_path);
                }
                if let Some(found) = find_forbidden_wire_key(v, &child_path) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                let child_path = format!("{path}[{idx}]");
                if let Some(found) = find_forbidden_wire_key(item, &child_path) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

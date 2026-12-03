//! MCP tool definitions with JSON Schemas auto-generated from Rust types via `schemars`.

use schemars::{schema_for, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MCP_TOOL_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolDescriptor {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    #[serde(rename = "x-p2a-schema-version")]
    pub schema_version: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDocumentsArgs {
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetTopologyArgs {
    pub document_id: String,
    #[serde(default)]
    pub page_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchCatalogArgs {
    pub query: String,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateArchitectureArgs {
    pub document_id: String,
    #[serde(default)]
    pub strict_aws: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeTopologyPatchArgs {
    pub document_id: String,
    /// Raw JSON string representing a `TopologyPatch` (strictly screened by `parse_ai_wire_response`).
    pub patch_json: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommitProposalArgs {
    pub document_id: String,
    pub proposal_id: String,
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approval_token_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportArchitectureArgs {
    pub document_id: String,
    /// Target format: `svg | png | drawio | mermaid`.
    pub format: String,
    /// Workspace-relative output path (absolute paths and `..` traversal are rejected).
    pub out_relative_path: String,
    #[serde(default)]
    pub page_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListVersionsArgs {
    pub document_id: String,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RequestRestoreVersionArgs {
    pub document_id: String,
    pub version_id: String,
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approval_token_id: Option<String>,
}

fn schema_value<T: JsonSchema>() -> Value {
    serde_json::to_value(schema_for!(T)).unwrap_or_else(|_| serde_json::json!({ "type": "object" }))
}

/// Returns the complete versioned catalog of MCP tools exposed by `prompt2aws-mcp`.
pub fn registered_tools() -> Vec<McpToolDescriptor> {
    vec![
        McpToolDescriptor {
            name: "p2a_list_documents".to_string(),
            description: "List architecture documents stored in the local SQLite workspace (read-only).".to_string(),
            input_schema: schema_value::<ListDocumentsArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_get_topology".to_string(),
            description: "Read semantic topology and topology_fingerprint for a document (strips layout_overrides and raw XML).".to_string(),
            input_schema: schema_value::<GetTopologyArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_search_catalog".to_string(),
            description: "Search AWS Architecture Icons catalog by service alias, acronym, or slug.".to_string(),
            input_schema: schema_value::<SearchCatalogArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_validate_architecture".to_string(),
            description: "Run 4-layer p2a-validator (schema, catalog, AWS scope, best practices) on a document.".to_string(),
            input_schema: schema_value::<ValidateArchitectureArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_propose_topology_patch".to_string(),
            description: "Validate and preview a semantic TopologyPatch via wire firewall + Edit Gate (never commits).".to_string(),
            input_schema: schema_value::<ProposeTopologyPatchArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_commit_proposal".to_string(),
            description: "Commit a validated proposal; requires a one-time semantically-bound approval token.".to_string(),
            input_schema: schema_value::<CommitProposalArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_export_architecture".to_string(),
            description: "Export a validated document to SVG/PNG/Draw.io/Mermaid inside the allowlisted workspace.".to_string(),
            input_schema: schema_value::<ExportArchitectureArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_list_versions".to_string(),
            description: "List immutable version history snapshots for a document (read-only).".to_string(),
            input_schema: schema_value::<ListVersionsArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_request_restore_version".to_string(),
            description: "Request restoring a historical snapshot (returns requires_approval + one-time token unless approved).".to_string(),
            input_schema: schema_value::<RequestRestoreVersionArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
    ]
}

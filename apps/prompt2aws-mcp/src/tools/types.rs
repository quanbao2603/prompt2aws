//! Shared MCP tool descriptor, profile, annotation, toolset, and execution-policy types (`MCP-0`, `S3-5`).

use std::collections::BTreeSet;

use clap::ValueEnum;
use schemars::{schema_for, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MCP_TOOL_SCHEMA_VERSION: u32 = 1;
pub const MCP_RESULT_VERSION: u32 = 2;
pub const P2A_TOOL_SCHEMA_VERSION_META_KEY: &str = "io.github.quanbao2603.prompt2aws/schemaVersion";

/// Canonical MCP Apps extension capability key (`ADR-020` §2.1).
pub const MCP_APPS_EXTENSION_ID: &str = "io.modelcontextprotocol/ui";
/// Optional Google Antigravity aux-pane UI extension capability key (`P2-2`).
pub const ANTIGRAVITY_UI_EXTENSION_ID: &str = "com.google.antigravity/ui";
/// Canonical MCP Apps UI resource MIME type.
pub const MCP_APP_MIME_TYPE: &str = "text/html;profile=mcp-app";
/// Read-only diagram viewer UI resource URI (`ADR-020` §2.1).
pub const UI_URI_DIAGRAM_VIEWER: &str = "ui://prompt2aws/diagram-viewer";
/// Read-only proposal diff & handoff UI resource URI (`ADR-020` §2.1).
pub const UI_URI_PROPOSAL_DIFF: &str = "ui://prompt2aws/proposal-diff";

/// Pre-curated MCP tool profile (`--profile <full|minimal|reviewer|architect|iac>`).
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
    ValueEnum,
    Default,
)]
#[serde(rename_all = "lowercase")]
pub enum ToolProfile {
    /// Complete registry resolved dynamically from `MCP_TOOL_REGISTRY`.
    #[default]
    Full,
    /// Minimal design/patch/export workflow (includes write-capable proposal/commit/create/export;
    /// NOT a read-only profile; still enforces `--read-only` and human approval gates).
    Minimal,
    /// Strictly audited read-only review/inspection profile (zero `MutatesWorkspaceOrDb` tools).
    Reviewer,
    /// Architecture design, AI synthesis, layout/simulation/pricing, and proposal workflow.
    Architect,
    /// IaC generation, static validation, import, drift comparison/sync, and proposal commit.
    Iac,
}

impl ToolProfile {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Minimal => "minimal",
            Self::Reviewer => "reviewer",
            Self::Architect => "architect",
            Self::Iac => "iac",
        }
    }
}

/// Parses `--profile <full|minimal|reviewer|architect|iac>`.
pub fn parse_tool_profile(raw: &str) -> Result<ToolProfile, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "full" => Ok(ToolProfile::Full),
        "minimal" => Ok(ToolProfile::Minimal),
        "reviewer" => Ok(ToolProfile::Reviewer),
        "architect" => Ok(ToolProfile::Architect),
        "iac" => Ok(ToolProfile::Iac),
        other => Err(format!(
            "unknown --profile '{other}'; expected one of: full, minimal, reviewer, architect, iac"
        )),
    }
}

/// Logical workflow toolset for `--toolsets` filtering across `tools/list` and `tools/call`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolToolset {
    Core,
    Workbench,
    Eca,
    Ai,
    Lifecycle,
}

impl ToolToolset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Workbench => "workbench",
            Self::Eca => "eca",
            Self::Ai => "ai",
            Self::Lifecycle => "lifecycle",
        }
    }

    pub fn all() -> BTreeSet<Self> {
        [
            Self::Core,
            Self::Workbench,
            Self::Eca,
            Self::Ai,
            Self::Lifecycle,
        ]
        .into_iter()
        .collect()
    }
}

/// Parses `--toolsets <all|core,workbench,eca,ai,lifecycle>` into a validated toolset set.
pub fn parse_toolset_spec(spec: &str) -> Result<BTreeSet<ToolToolset>, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("all") {
        return Ok(ToolToolset::all());
    }
    let mut set = BTreeSet::new();
    for raw in trimmed.split(',') {
        let token = raw.trim().to_ascii_lowercase();
        if token.is_empty() {
            return Err("empty toolset entry in --toolsets list".to_string());
        }
        let ts = match token.as_str() {
            "all" => return Ok(ToolToolset::all()),
            "core" => ToolToolset::Core,
            "workbench" => ToolToolset::Workbench,
            "eca" => ToolToolset::Eca,
            "ai" => ToolToolset::Ai,
            "lifecycle" => ToolToolset::Lifecycle,
            other => {
                return Err(format!(
                    "unknown toolset '{other}'; expected 'all' or comma-separated list from: core, workbench, eca, ai, lifecycle"
                ));
            }
        };
        set.insert(ts);
    }
    if set.is_empty() {
        return Err("at least one toolset must be enabled".to_string());
    }
    Ok(set)
}

/// Deterministic canonical key for binding pagination cursors to active toolsets.
pub fn toolsets_filter_key(enabled: &BTreeSet<ToolToolset>) -> String {
    enabled
        .iter()
        .map(|t| t.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

/// Explicit pre-dispatch execution policy (`--read-only` checks THIS enum, never `readOnlyHint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolExecutionPolicy {
    ReadOnlyCompute,
    MutatesWorkspaceOrDb,
    NetworkReadOnly,
}

/// Fine-grained authorization/policy scope required by an MCP tool (`S3-5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionScope {
    /// Read-only inspection of workspace documents, catalog, versions, or audit metadata.
    WorkspaceRead,
    /// Persisting workspace records or durable proposals (still gated by human approval).
    WorkspaceWrite,
    /// Writing rendered export artifacts into allowlisted workspace paths.
    WorkspaceExport,
    /// Outbound network inference or cloud discovery reads (subject to SSRF/BYOK policy).
    NetworkRead,
    /// Committing or requesting human-approved state transitions.
    ApprovalRequired,
}

/// Const-friendly advisory MCP tool annotation specification (`S3-5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpToolAnnotationsSpec {
    pub title: &'static str,
    pub read_only_hint: bool,
    pub destructive_hint: bool,
    pub idempotent_hint: bool,
    pub open_world_hint: bool,
}

impl McpToolAnnotationsSpec {
    pub fn to_annotations(self) -> McpToolAnnotations {
        McpToolAnnotations {
            title: self.title.to_string(),
            read_only_hint: self.read_only_hint,
            destructive_hint: self.destructive_hint,
            idempotent_hint: self.idempotent_hint,
            open_world_hint: self.open_world_hint,
        }
    }
}

/// MCP `2025-03-26` advisory tool annotations (metadata only; never used for authorization).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolAnnotations {
    pub title: String,
    pub read_only_hint: bool,
    pub destructive_hint: bool,
    pub idempotent_hint: bool,
    pub open_world_hint: bool,
}

/// Serialized MCP tool descriptor returned by `tools/list`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolDescriptor {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    #[serde(
        rename = "outputSchema",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub output_schema: Option<Value>,
    pub annotations: McpToolAnnotations,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl McpToolDescriptor {
    /// Builds the JSON object representation directly without re-traversing nested schema ASTs.
    pub fn to_value(&self) -> Value {
        let mut map = serde_json::Map::with_capacity(6);
        map.insert("name".to_string(), Value::String(self.name.clone()));
        map.insert(
            "description".to_string(),
            Value::String(self.description.clone()),
        );
        map.insert("inputSchema".to_string(), self.input_schema.clone());
        if let Some(ref out_schema) = self.output_schema {
            map.insert("outputSchema".to_string(), out_schema.clone());
        }
        map.insert(
            "annotations".to_string(),
            serde_json::json!({
                "title": self.annotations.title,
                "readOnlyHint": self.annotations.read_only_hint,
                "destructiveHint": self.annotations.destructive_hint,
                "idempotentHint": self.annotations.idempotent_hint,
                "openWorldHint": self.annotations.open_world_hint,
            }),
        );
        if let Some(ref meta) = self.meta {
            map.insert("_meta".to_string(), meta.clone());
        }
        Value::Object(map)
    }
}

/// Internal registry entry pairing the public descriptor with toolsets and enforcement policy.
#[derive(Debug, Clone)]
pub struct RegisteredTool {
    pub descriptor: McpToolDescriptor,
    pub toolsets: Vec<ToolToolset>,
    pub policy: ToolExecutionPolicy,
}

pub(crate) fn schema_value<T: JsonSchema>() -> Value {
    let mut val = serde_json::to_value(schema_for!(T))
        .unwrap_or_else(|_| serde_json::json!({ "type": "object" }));
    strip_schema_boilerplate(&mut val, false);
    val
}

pub(crate) fn strip_schema_boilerplate(val: &mut Value, in_keyed_map: bool) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                strip_schema_boilerplate(item, false);
            }
        }
        Value::Object(map) => {
            if !in_keyed_map {
                map.remove("$schema");
                map.remove("title");
                if let Some(Value::String(fmt)) = map.get("format") {
                    if matches!(
                        fmt.as_str(),
                        "uint" | "uint8" | "uint16" | "uint32" | "uint64" | "int32" | "int64"
                    ) {
                        map.remove("format");
                    }
                }
            }
            for (k, v) in map.iter_mut() {
                let child_is_keyed = !in_keyed_map
                    && matches!(
                        k.as_str(),
                        "properties" | "patternProperties" | "definitions" | "$defs"
                    );
                strip_schema_boilerplate(v, child_is_keyed);
            }
        }
        _ => {}
    }
}

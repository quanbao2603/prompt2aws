//! Shared MCP tool descriptor, annotation, toolset, and execution-policy types (`MCP-0`).

use std::collections::BTreeSet;

use schemars::{schema_for, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MCP_TOOL_SCHEMA_VERSION: u32 = 1;
pub const MCP_RESULT_VERSION: u32 = 2;
pub const P2A_TOOL_SCHEMA_VERSION_META_KEY: &str = "io.github.quanbao2603.prompt2aws/schemaVersion";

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

impl RegisteredTool {
    pub(super) fn with_output_schema<O: JsonSchema>(mut self) -> Self {
        self.descriptor.output_schema = Some(schema_value::<O>());
        self
    }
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

pub(super) fn build_tool<T: JsonSchema>(
    name: &str,
    description: impl Into<String>,
    toolsets: Vec<ToolToolset>,
    policy: ToolExecutionPolicy,
    annotations: McpToolAnnotations,
) -> RegisteredTool {
    RegisteredTool {
        descriptor: McpToolDescriptor {
            name: name.to_string(),
            description: description.into(),
            input_schema: schema_value::<T>(),
            output_schema: None,
            annotations,
            meta: Some(serde_json::json!({
                P2A_TOOL_SCHEMA_VERSION_META_KEY: MCP_TOOL_SCHEMA_VERSION
            })),
        },
        toolsets,
        policy,
    }
}

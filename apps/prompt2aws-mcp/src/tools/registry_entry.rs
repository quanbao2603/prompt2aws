//! Single-source MCP tool registry entry and builder definitions (`S3-5`, `ADR-024`).

use std::fmt;

use schemars::JsonSchema;
use serde_json::Value;

use super::types::{
    schema_value, ActionScope, McpToolAnnotationsSpec, McpToolDescriptor, RegisteredTool,
    ToolExecutionPolicy, ToolProfile, ToolToolset, MCP_TOOL_SCHEMA_VERSION,
    P2A_TOOL_SCHEMA_VERSION_META_KEY,
};

/// Single-source declarative entry driving `tools/list`, schemas, profiles, policy catalog,
/// async routing, and MCP App UI URIs (`S3-5`, `ADR-024`).
#[derive(Clone, Copy)]
pub struct McpToolEntry {
    pub name: &'static str,
    pub description: &'static str,
    pub description_fn: Option<fn() -> String>,
    pub toolsets: &'static [ToolToolset],
    pub input_schema_fn: fn() -> Value,
    pub output_schema_fn: Option<fn() -> Value>,
    pub profiles: &'static [ToolProfile],
    pub required_scopes: &'static [ActionScope],
    pub policy: ToolExecutionPolicy,
    pub read_only: bool,
    pub mutates_workspace: bool,
    pub is_async: bool,
    pub ui_resource_uri: Option<&'static str>,
    pub annotations: McpToolAnnotationsSpec,
}

impl fmt::Debug for McpToolEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpToolEntry")
            .field("name", &self.name)
            .field("toolsets", &self.toolsets)
            .field("profiles", &self.profiles)
            .field("required_scopes", &self.required_scopes)
            .field("policy", &self.policy)
            .field("read_only", &self.read_only)
            .field("mutates_workspace", &self.mutates_workspace)
            .field("is_async", &self.is_async)
            .field("ui_resource_uri", &self.ui_resource_uri)
            .field("annotations", &self.annotations)
            .finish()
    }
}

impl McpToolEntry {
    pub fn resolved_description(&self) -> String {
        match self.description_fn {
            Some(f) => f(),
            None => self.description.to_string(),
        }
    }

    pub fn input_schema(&self) -> Value {
        (self.input_schema_fn)()
    }

    pub fn output_schema(&self) -> Option<Value> {
        self.output_schema_fn.map(|f| f())
    }

    pub fn to_registered_tool(&self) -> RegisteredTool {
        RegisteredTool {
            descriptor: McpToolDescriptor {
                name: self.name.to_string(),
                description: self.resolved_description(),
                input_schema: self.input_schema(),
                output_schema: self.output_schema(),
                annotations: self.annotations.to_annotations(),
                meta: Some(serde_json::json!({
                    P2A_TOOL_SCHEMA_VERSION_META_KEY: MCP_TOOL_SCHEMA_VERSION
                })),
            },
            toolsets: self.toolsets.to_vec(),
            policy: self.policy,
        }
    }

    pub(crate) const fn with_output_schema<O: JsonSchema>(mut self) -> Self {
        self.output_schema_fn = Some(schema_value::<O>);
        self
    }

    pub(crate) const fn with_profiles(mut self, profiles: &'static [ToolProfile]) -> Self {
        self.profiles = profiles;
        self
    }

    pub(crate) const fn with_scopes(mut self, scopes: &'static [ActionScope]) -> Self {
        self.required_scopes = scopes;
        self
    }

    pub(crate) const fn with_ui_resource(mut self, uri: &'static str) -> Self {
        self.ui_resource_uri = Some(uri);
        self
    }

    pub(crate) const fn with_input_schema_fn(mut self, f: fn() -> Value) -> Self {
        self.input_schema_fn = f;
        self
    }

    pub(crate) const fn with_description_fn(mut self, f: fn() -> String) -> Self {
        self.description_fn = Some(f);
        self
    }
}

pub(crate) const fn build_tool<T: JsonSchema>(
    name: &'static str,
    description: &'static str,
    toolsets: &'static [ToolToolset],
    policy: ToolExecutionPolicy,
    annotations: McpToolAnnotationsSpec,
    is_async: bool,
) -> McpToolEntry {
    let mutates_workspace = matches!(policy, ToolExecutionPolicy::MutatesWorkspaceOrDb);
    let read_only = !mutates_workspace;
    let default_scopes: &'static [ActionScope] = match policy {
        ToolExecutionPolicy::ReadOnlyCompute => &[ActionScope::WorkspaceRead],
        ToolExecutionPolicy::NetworkReadOnly => {
            &[ActionScope::WorkspaceRead, ActionScope::NetworkRead]
        }
        ToolExecutionPolicy::MutatesWorkspaceOrDb => {
            &[ActionScope::WorkspaceWrite, ActionScope::ApprovalRequired]
        }
    };
    McpToolEntry {
        name,
        description,
        description_fn: None,
        toolsets,
        input_schema_fn: schema_value::<T>,
        output_schema_fn: None,
        profiles: &[],
        required_scopes: default_scopes,
        policy,
        read_only,
        mutates_workspace,
        is_async,
        ui_resource_uri: None,
        annotations,
    }
}

pub(crate) const fn concat_tool_slices<const N: usize>(
    seed: McpToolEntry,
    groups: &[&[McpToolEntry]],
) -> [McpToolEntry; N] {
    let mut out = [seed; N];
    let mut idx = 0;
    let mut g = 0;
    while g < groups.len() {
        let group = groups[g];
        let mut i = 0;
        while i < group.len() {
            if idx < N {
                out[idx] = group[i];
            }
            idx += 1;
            i += 1;
        }
        g += 1;
    }
    out
}

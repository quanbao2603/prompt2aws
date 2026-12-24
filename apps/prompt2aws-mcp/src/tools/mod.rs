//! MCP tool registry assembly, profile catalog, toolset filtering, and UI metadata (`MCP-0`, `S3-5`).

pub use self::ai::{
    AskArchitectureArgs, DistillSpecArgs, ListModelProfilesArgs, ProposeAiEditArgs,
};
pub(crate) mod core;
pub(crate) use self::args::core::{
    CommitProposalArgs, DiffVersionArgs, DuplicateDocumentArgs, ExportArchitectureArgs,
    GenerateArchitecturePreviewArgs, GetHistoryStatusArgs, GetTopologyArgs, ListDocumentsArgs,
    ListPagesArgs, ListVersionsArgs, ProposePageChangeArgs, ProposeTopologyPatchArgs,
    RenderPreviewImageArgs, RequestRestoreVersionArgs, SearchCatalogArgs, ValidateArchitectureArgs,
};
pub(crate) use self::args::eca::{
    CompareSourcesArgs, CompareWorkspaceDriftArgs, EvaluateGuardrailsArgs, GetDriftReportArgs,
    ImportCloudFormationPreviewArgs, ImportIacPreviewArgs, ListWorkspaceIacFilesArgs,
    PreviewFindingAutofixArgs, ProposeDiagramToIacArgs, ProposeIacToDiagramArgs,
    ReviewArchitectureArgs, ReviewAwsLiveArgs, ValidateIacArgs,
};
pub(crate) use self::args::workbench::{
    GenerateSpecArgs, ImportMermaidPreviewArgs, MiniStackSandboxActionArg, MiniStackSandboxArgs,
    RunSimulationArgs,
};
pub(crate) use self::args::workbench_core::{
    CreateDocumentArgs, DiscoverPreviewArgs, EstimatePricingArgs, GenerateTerraformArgs,
    ImportDocumentPreviewArgs, ImportDrawioPreviewArgs, RenderLayoutSummaryArgs,
};
pub(crate) mod ai;
pub(crate) mod eca;
pub(crate) mod enums;
pub(crate) mod enums_ext;
pub use self::enums::*;
pub use self::enums_ext::*;
pub(crate) mod lifecycle;
pub use self::lifecycle::{
    GetProposalArgs, ListAuditEventsArgs, ListProposalsArgs, RequestDeleteDocumentArgs,
};
pub mod profiles;
pub use self::profiles::{
    parse_tool_profile, policy_tool_catalog, profile_allows_tool, profile_tool_names,
    shared_policy_tool_catalog, KNOWN_MCP_PROFILES, KNOWN_MCP_TOOLSETS,
};
pub mod registry_entry;
#[cfg(test)]
mod registry_tests;
pub(crate) mod schemas;
pub mod types;
pub use self::types::{
    parse_toolset_spec, toolsets_filter_key, ActionScope, McpToolAnnotations,
    McpToolAnnotationsSpec, McpToolDescriptor, RegisteredTool, ToolExecutionPolicy, ToolProfile,
    ToolToolset, ANTIGRAVITY_UI_EXTENSION_ID, MCP_APPS_EXTENSION_ID, MCP_APP_MIME_TYPE,
    MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION, P2A_TOOL_SCHEMA_VERSION_META_KEY,
    UI_URI_DIAGRAM_VIEWER, UI_URI_PROPOSAL_DIFF,
};
pub(crate) mod args;
pub(crate) mod workbench;
pub use self::registry_entry::McpToolEntry;
pub(crate) use self::types::strip_schema_boilerplate;

use std::collections::BTreeSet;
use std::sync::OnceLock;

use p2a_application::EffectiveMcpPolicy;
use serde_json::{json, Value};

const TOTAL_MCP_TOOLS: usize = core::CORE_TOOL_ENTRIES.len()
    + lifecycle::LIFECYCLE_TOOL_ENTRIES.len()
    + ai::AI_TOOL_ENTRIES.len()
    + workbench::WORKBENCH_TOOL_ENTRIES.len()
    + eca::ECA_TOOL_ENTRIES.len();

const MCP_TOOL_REGISTRY_STORAGE: [McpToolEntry; TOTAL_MCP_TOOLS] =
    registry_entry::concat_tool_slices(
        core::CORE_TOOL_ENTRIES[0],
        &[
            core::CORE_TOOL_ENTRIES,
            lifecycle::LIFECYCLE_TOOL_ENTRIES,
            ai::AI_TOOL_ENTRIES,
            workbench::WORKBENCH_TOOL_ENTRIES,
            eca::ECA_TOOL_ENTRIES,
        ],
    );

/// Declarative single-source registry driving schemas, profiles, policy catalog, async routing,
/// MCP App UI URIs, and sync/async tool dispatch (`S3-5`, `ADR-024`).
pub const MCP_TOOL_REGISTRY: &[McpToolEntry] = &MCP_TOOL_REGISTRY_STORAGE;

/// Looks up a single-source [`McpToolEntry`] by exact MCP tool name.
pub fn find_tool_entry(name: &str) -> Option<&'static McpToolEntry> {
    MCP_TOOL_REGISTRY.iter().find(|entry| entry.name == name)
}

pub(crate) fn find_policy_visible_tool_entry(
    name: &str,
    policy: &EffectiveMcpPolicy,
) -> Option<&'static McpToolEntry> {
    if !policy.is_tool_visible(name) {
        return None;
    }
    find_tool_entry(name)
}

/// Maps inspection/proposal tools to their read-only MCP App UI resource URI from `MCP_TOOL_REGISTRY`.
pub fn ui_resource_uri_for_tool(tool_name: &str) -> Option<&'static str> {
    find_tool_entry(tool_name).and_then(|entry| entry.ui_resource_uri)
}

/// Returns `_meta` (`ui` and optional `com.google.antigravity/ui` `aux_pane`) for UI-linked tools.
pub fn tool_ui_meta_for_host(
    tool_name: &str,
    include_mcp_apps: bool,
    include_antigravity_aux_pane: bool,
) -> Option<Value> {
    let uri = ui_resource_uri_for_tool(tool_name)?;
    let mut meta = serde_json::Map::new();
    if include_mcp_apps {
        meta.insert("ui".to_string(), json!({ "resourceUri": uri }));
    }
    if include_antigravity_aux_pane {
        meta.insert(
            types::ANTIGRAVITY_UI_EXTENSION_ID.to_string(),
            json!({
                "displayMode": "aux_pane",
                "resourceUri": uri
            }),
        );
    }
    (!meta.is_empty()).then_some(Value::Object(meta))
}

/// Returns the `_meta` object (`{ "ui": { "resourceUri": ... } }`) for UI-linked tools when active.
pub fn tool_ui_meta(tool_name: &str) -> Option<Value> {
    tool_ui_meta_for_host(tool_name, true, false)
}

struct CachedToolEntry {
    tool: RegisteredTool,
    val_with_out: Value,
    json_with_out: String,
    val_no_out: Value,
    json_no_out: String,
}

fn all_registered_tools() -> Vec<RegisteredTool> {
    let mut tools = core::core_registered_tools();
    tools.extend(lifecycle::lifecycle_registered_tools());
    tools.extend(ai::ai_registered_tools());
    tools.extend(workbench::workbench_registered_tools());
    tools.extend(eca::eca_registered_tools());
    tools
}

fn cached_tools() -> &'static [CachedToolEntry] {
    static REGISTERED_TOOLS_CACHE: OnceLock<Vec<CachedToolEntry>> = OnceLock::new();
    REGISTERED_TOOLS_CACHE.get_or_init(|| {
        all_registered_tools()
            .into_iter()
            .map(|tool| {
                let val_with_out = tool.descriptor.to_value();
                let json_with_out =
                    serde_json::to_string(&val_with_out).unwrap_or_else(|_| "{}".to_string());
                let mut no_out_desc = tool.descriptor.clone();
                no_out_desc.output_schema = None;
                let val_no_out = no_out_desc.to_value();
                let json_no_out =
                    serde_json::to_string(&val_no_out).unwrap_or_else(|_| "{}".to_string());
                CachedToolEntry {
                    tool,
                    val_with_out,
                    json_with_out,
                    val_no_out,
                    json_no_out,
                }
            })
            .collect()
    })
}

pub(crate) fn policy_visible_tool_values(
    policy: &EffectiveMcpPolicy,
    include_output_schema: bool,
    include_mcp_apps_meta: bool,
    include_antigravity_aux_pane: bool,
) -> Vec<(std::borrow::Cow<'static, Value>, usize)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for entry in cached_tools() {
        let name = &entry.tool.descriptor.name;
        if !policy.is_tool_visible(name) || !seen.insert(name.as_str()) {
            continue;
        }
        let (base_val, base_bytes) = if include_output_schema {
            (&entry.val_with_out, entry.json_with_out.len())
        } else {
            (&entry.val_no_out, entry.json_no_out.len())
        };
        if include_mcp_apps_meta || include_antigravity_aux_pane {
            if let Some(ui_meta) =
                tool_ui_meta_for_host(name, include_mcp_apps_meta, include_antigravity_aux_pane)
            {
                if let Some(extra_meta) = ui_meta.as_object() {
                    let mut cloned = base_val.clone();
                    if let Some(obj) = cloned.as_object_mut() {
                        let meta_entry =
                            obj.entry("_meta".to_string()).or_insert_with(|| json!({}));
                        if let Some(meta_obj) = meta_entry.as_object_mut() {
                            for (k, v) in extra_meta {
                                meta_obj.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    let extra = serde_json::to_vec(&cloned).map_or(base_bytes, |v| v.len());
                    out.push((std::borrow::Cow::Owned(cloned), extra));
                    continue;
                }
            }
        }
        out.push((std::borrow::Cow::Borrowed(base_val), base_bytes));
    }
    out
}

pub(crate) fn policy_visible_tool_json_strs(
    policy: &EffectiveMcpPolicy,
    include_output_schema: bool,
    include_mcp_apps_meta: bool,
    include_antigravity_aux_pane: bool,
) -> Vec<std::borrow::Cow<'static, str>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for entry in cached_tools() {
        let name = &entry.tool.descriptor.name;
        if !policy.is_tool_visible(name) || !seen.insert(name.as_str()) {
            continue;
        }
        if include_mcp_apps_meta || include_antigravity_aux_pane {
            if let Some(ui_meta) =
                tool_ui_meta_for_host(name, include_mcp_apps_meta, include_antigravity_aux_pane)
            {
                if let Some(extra_meta) = ui_meta.as_object() {
                    let mut cloned = if include_output_schema {
                        entry.val_with_out.clone()
                    } else {
                        entry.val_no_out.clone()
                    };
                    if let Some(obj) = cloned.as_object_mut() {
                        let meta_entry =
                            obj.entry("_meta".to_string()).or_insert_with(|| json!({}));
                        if let Some(meta_obj) = meta_entry.as_object_mut() {
                            for (k, v) in extra_meta {
                                meta_obj.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    let s = serde_json::to_string(&cloned).unwrap_or_else(|_| "{}".to_string());
                    out.push(std::borrow::Cow::Owned(s));
                    continue;
                }
            }
        }
        let s = if include_output_schema {
            entry.json_with_out.as_str()
        } else {
            entry.json_no_out.as_str()
        };
        out.push(std::borrow::Cow::Borrowed(s));
    }
    out
}

/// Returns deduplicated MCP tools matching `enabled` toolsets ∩ `profile`, optionally including
/// `outputSchema` (emitted in modern `2026-07-28`, stripped in legacy `2025-03-26`).
pub fn registered_tools_for_effective(
    enabled: &BTreeSet<ToolToolset>,
    profile: ToolProfile,
    include_output_schema: bool,
) -> Vec<McpToolDescriptor> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for entry in cached_tools() {
        let entry = &entry.tool;
        if !entry.toolsets.iter().any(|ts| enabled.contains(ts)) {
            continue;
        }
        if !profiles::profile_allows_tool(profile, &entry.descriptor.name) {
            continue;
        }
        let mut desc = entry.descriptor.clone();
        if !include_output_schema {
            desc.output_schema = None;
        }
        if seen.insert(desc.name.clone()) {
            out.push(desc);
        }
    }
    out
}

/// Returns deduplicated MCP tools filtered by `EffectiveMcpPolicy`, optionally including
/// `outputSchema` (`2026-07-28`) and `_meta.ui` (`--enable-mcp-apps` + negotiated UI host).
pub fn registered_tools_for_policy(
    policy: &EffectiveMcpPolicy,
    include_output_schema: bool,
    include_mcp_apps_meta: bool,
) -> Vec<McpToolDescriptor> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for entry in cached_tools() {
        let entry = &entry.tool;
        if !policy.is_tool_visible(&entry.descriptor.name) {
            continue;
        }
        let mut desc = entry.descriptor.clone();
        if !include_output_schema {
            desc.output_schema = None;
        }
        if include_mcp_apps_meta {
            if let Some(ui_meta) = tool_ui_meta(&desc.name) {
                if let Some(ui_val) = ui_meta.get("ui").cloned() {
                    if let Some(meta_obj) =
                        desc.meta.get_or_insert_with(|| json!({})).as_object_mut()
                    {
                        meta_obj.insert("ui".to_string(), ui_val);
                    }
                }
            }
        }
        if seen.insert(desc.name.clone()) {
            out.push(desc);
        }
    }
    out
}

/// Returns the deduplicated list of registered MCP tools matching `enabled` toolsets
/// in deterministic registration order.
pub fn registered_tools_for(enabled: &BTreeSet<ToolToolset>) -> Vec<McpToolDescriptor> {
    registered_tools_for_effective(enabled, ToolProfile::Full, true)
}

/// Returns the versioned catalog of the complete set of MCP tools exposed by `prompt2aws-mcp`.
pub fn registered_tools() -> Vec<McpToolDescriptor> {
    registered_tools_for(&ToolToolset::all())
}

/// Looks up a tool by exact name ONLY if enabled by `enabled` toolsets ∩ `profile`.
pub fn find_effective_tool(
    name: &str,
    enabled: &BTreeSet<ToolToolset>,
    profile: ToolProfile,
) -> Option<RegisteredTool> {
    cached_tools()
        .iter()
        .map(|c| &c.tool)
        .find(|entry| {
            entry.descriptor.name == name
                && entry.toolsets.iter().any(|t| enabled.contains(t))
                && profiles::profile_allows_tool(profile, name)
        })
        .cloned()
}

/// Looks up a tool by exact name ONLY if permitted visible by `policy`.
pub fn find_policy_visible_tool(name: &str, policy: &EffectiveMcpPolicy) -> Option<RegisteredTool> {
    if !policy.is_tool_visible(name) {
        return None;
    }
    cached_tools()
        .iter()
        .map(|c| &c.tool)
        .find(|entry| entry.descriptor.name == name)
        .cloned()
}

/// Returns `true` when `method`/`params` represent an async-capable MCP call.
pub(crate) fn is_async_rpc_call(method: &str, params: &Value) -> bool {
    if method == "resources/read" {
        return params.get("uri").and_then(Value::as_str).is_some_and(|u| {
            let base = u.split_once('?').map_or(u, |(b, _)| b);
            base.ends_with("/preview.png")
        });
    }
    if method != "tools/call" {
        return false;
    }
    params
        .get("name")
        .and_then(Value::as_str)
        .and_then(find_tool_entry)
        .is_some_and(|entry| entry.is_async)
}

/// Looks up a tool by exact name ONLY if enabled by `enabled` toolsets.
pub fn find_enabled_tool(name: &str, enabled: &BTreeSet<ToolToolset>) -> Option<RegisteredTool> {
    find_effective_tool(name, enabled, ToolProfile::Full)
}

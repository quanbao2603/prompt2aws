//! MCP tool registry assembly, toolset filtering, deduplication, and execution policy (`MCP-0`, `S3-5`).

pub mod ai;
pub(crate) mod call_ctx;
pub mod core;
pub mod core_args;
pub mod eca;
pub mod eca_args;
pub mod enums;
pub mod enums_ext;
pub mod lifecycle;
pub mod output_schemas;
pub mod output_schemas_extra;
pub mod output_schemas_nested;
pub mod output_schemas_proposals;
pub mod policy_catalog;
pub mod profiles;
pub mod registry_entry;
pub mod types;
pub mod workbench;

#[cfg(test)]
mod registry_tests;

use std::collections::BTreeSet;
use std::sync::OnceLock;

use p2a_application::EffectiveMcpPolicy;

pub use self::ai::{
    AskArchitectureArgs, DistillSpecArgs, ListModelProfilesArgs, ProposeAiEditArgs,
};
pub use self::core::{
    CommitProposalArgs, DiffVersionArgs, DuplicateDocumentArgs, ExportArchitectureArgs,
    GenerateArchitecturePreviewArgs, GetHistoryStatusArgs, GetTopologyArgs, ListDocumentsArgs,
    ListPagesArgs, ListVersionsArgs, ProposePageChangeArgs, ProposeTopologyPatchArgs,
    RenderPreviewImageArgs, RequestRestoreVersionArgs, SearchCatalogArgs, ValidateArchitectureArgs,
};
pub use self::eca::{
    CompareSourcesArgs, CompareWorkspaceDriftArgs, EvaluateGuardrailsArgs, GetDriftReportArgs,
    ImportCloudFormationPreviewArgs, ImportIacPreviewArgs, ListWorkspaceIacFilesArgs,
    PreviewFindingAutofixArgs, ProposeDiagramToIacArgs, ProposeIacToDiagramArgs,
    ReviewArchitectureArgs, ReviewAwsLiveArgs, ValidateIacArgs,
};
pub use self::enums::*;
pub use self::lifecycle::{
    GetProposalArgs, ListAuditEventsArgs, ListProposalsArgs, RequestDeleteDocumentArgs,
};
pub use self::policy_catalog::{
    policy_tool_catalog, shared_policy_tool_catalog, KNOWN_MCP_PROFILES, KNOWN_MCP_TOOLSETS,
};
pub use self::profiles::{parse_tool_profile, ToolProfile};
pub use self::types::{
    parse_toolset_spec, toolsets_filter_key, ActionScope, McpToolAnnotations,
    McpToolAnnotationsSpec, McpToolDescriptor, McpToolEntry, RegisteredTool, ToolExecutionPolicy,
    ToolToolset, MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION, P2A_TOOL_SCHEMA_VERSION_META_KEY,
};
pub use self::workbench::{
    CreateDocumentArgs, DiscoverPreviewArgs, EstimatePricingArgs, GenerateTerraformArgs,
    ImportDocumentPreviewArgs, ImportDrawioPreviewArgs, PricingWhatIfArg, RenderLayoutSummaryArgs,
    RunSimulationArgs,
};

const TOTAL_MCP_TOOLS: usize = core::CORE_TOOL_ENTRIES.len()
    + lifecycle::LIFECYCLE_TOOL_ENTRIES.len()
    + ai::AI_TOOL_ENTRIES.len()
    + workbench::WORKBENCH_TOOL_ENTRIES.len()
    + eca::ECA_TOOL_ENTRIES.len();

const MCP_TOOL_REGISTRY_STORAGE: [McpToolEntry; TOTAL_MCP_TOOLS] = types::concat_tool_slices(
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

struct CachedToolEntry {
    tool: RegisteredTool,
    val_with_out: serde_json::Value,
    json_with_out: String,
    val_no_out: serde_json::Value,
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
) -> Vec<(std::borrow::Cow<'static, serde_json::Value>, usize)> {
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
            if let Some(ui_meta) = crate::protocol::mcp_apps::tool_ui_meta_for_host(
                name,
                include_mcp_apps_meta,
                include_antigravity_aux_pane,
            ) {
                if let Some(extra_meta) = ui_meta.as_object() {
                    let mut cloned = base_val.clone();
                    if let Some(obj) = cloned.as_object_mut() {
                        let meta_entry = obj
                            .entry("_meta".to_string())
                            .or_insert_with(|| serde_json::json!({}));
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
            if let Some(ui_meta) = crate::protocol::mcp_apps::tool_ui_meta_for_host(
                name,
                include_mcp_apps_meta,
                include_antigravity_aux_pane,
            ) {
                if let Some(extra_meta) = ui_meta.as_object() {
                    let mut cloned = if include_output_schema {
                        entry.val_with_out.clone()
                    } else {
                        entry.val_no_out.clone()
                    };
                    if let Some(obj) = cloned.as_object_mut() {
                        let meta_entry = obj
                            .entry("_meta".to_string())
                            .or_insert_with(|| serde_json::json!({}));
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
        if !profile.allows_tool(&entry.descriptor.name) {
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
            if let Some(ui_meta) = crate::protocol::mcp_apps::tool_ui_meta(&desc.name) {
                if let Some(ui_val) = ui_meta.get("ui").cloned() {
                    if let Some(meta_obj) = desc
                        .meta
                        .get_or_insert_with(|| serde_json::json!({}))
                        .as_object_mut()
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
                && profile.allows_tool(name)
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

/// Looks up a tool by exact name ONLY if enabled by `enabled` toolsets.
pub fn find_enabled_tool(name: &str, enabled: &BTreeSet<ToolToolset>) -> Option<RegisteredTool> {
    find_effective_tool(name, enabled, ToolProfile::Full)
}

//! MCP tool registry assembly, toolset filtering, deduplication, and execution policy (`MCP-0`).

pub mod ai;
pub mod core;
pub mod eca;
pub mod lifecycle;
pub mod output_schemas;
pub mod profiles;
pub mod types;
pub mod workbench;

use std::collections::BTreeSet;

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
    ReviewArchitectureArgs, ValidateIacArgs,
};
pub use self::lifecycle::{
    GetProposalArgs, ListAuditEventsArgs, ListProposalsArgs, RequestDeleteDocumentArgs,
};
pub use self::profiles::{
    parse_tool_profile, ToolProfile, ARCHITECT_PROFILE_TOOLS, IAC_PROFILE_TOOLS,
    MINIMAL_PROFILE_TOOLS, REVIEWER_PROFILE_TOOLS,
};
pub use self::types::{
    parse_toolset_spec, toolsets_filter_key, McpToolAnnotations, McpToolDescriptor, RegisteredTool,
    ToolExecutionPolicy, ToolToolset, MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION,
};
pub use self::workbench::{
    CreateDocumentArgs, DiscoverPreviewArgs, EstimatePricingArgs, GenerateTerraformArgs,
    PricingWhatIfArg, RenderLayoutSummaryArgs, RunSimulationArgs,
};

fn all_registered_tools() -> Vec<RegisteredTool> {
    let mut tools = core::core_registered_tools();
    tools.extend(lifecycle::lifecycle_registered_tools());
    tools.extend(ai::ai_registered_tools());
    tools.extend(workbench::workbench_registered_tools());
    tools.extend(eca::eca_registered_tools());
    tools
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
    for mut entry in all_registered_tools() {
        if !entry.toolsets.iter().any(|ts| enabled.contains(ts)) {
            continue;
        }
        if !profile.allows_tool(&entry.descriptor.name) {
            continue;
        }
        if !include_output_schema {
            entry.descriptor.output_schema = None;
        }
        if seen.insert(entry.descriptor.name.clone()) {
            out.push(entry.descriptor);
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
    for mut entry in all_registered_tools() {
        if !policy.is_tool_visible(&entry.descriptor.name) {
            continue;
        }
        if !include_output_schema {
            entry.descriptor.output_schema = None;
        }
        if include_mcp_apps_meta {
            entry.descriptor.meta = crate::protocol::mcp_apps::tool_ui_meta(&entry.descriptor.name);
        }
        if seen.insert(entry.descriptor.name.clone()) {
            out.push(entry.descriptor);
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
    all_registered_tools().into_iter().find(|entry| {
        entry.descriptor.name == name
            && entry.toolsets.iter().any(|t| enabled.contains(t))
            && profile.allows_tool(name)
    })
}

/// Looks up a tool by exact name ONLY if permitted visible by `policy`.
pub fn find_policy_visible_tool(name: &str, policy: &EffectiveMcpPolicy) -> Option<RegisteredTool> {
    if !policy.is_tool_visible(name) {
        return None;
    }
    all_registered_tools()
        .into_iter()
        .find(|entry| entry.descriptor.name == name)
}

/// Looks up a tool by exact name ONLY if enabled by `enabled` toolsets.
pub fn find_enabled_tool(name: &str, enabled: &BTreeSet<ToolToolset>) -> Option<RegisteredTool> {
    find_effective_tool(name, enabled, ToolProfile::Full)
}

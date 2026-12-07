//! MCP tool registry assembly, toolset filtering, deduplication, and execution policy (`MCP-0`).

pub mod ai;
pub mod core;
pub mod eca;
pub mod lifecycle;
pub mod types;
pub mod workbench;

use std::collections::BTreeSet;

pub use self::ai::{AskArchitectureArgs, ListModelProfilesArgs, ProposeAiEditArgs};

pub use self::core::{
    CommitProposalArgs, DiffVersionArgs, DuplicateDocumentArgs, ExportArchitectureArgs,
    GenerateArchitecturePreviewArgs, GetTopologyArgs, ListDocumentsArgs, ListPagesArgs,
    ListVersionsArgs, ProposeTopologyPatchArgs, RequestRestoreVersionArgs, SearchCatalogArgs,
    ValidateArchitectureArgs,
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

/// Returns the deduplicated list of registered MCP tools matching `enabled` toolsets
/// in deterministic registration order.
pub fn registered_tools_for(enabled: &BTreeSet<ToolToolset>) -> Vec<McpToolDescriptor> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for entry in all_registered_tools() {
        if !entry.toolsets.iter().any(|ts| enabled.contains(ts)) {
            continue;
        }
        if seen.insert(entry.descriptor.name.clone()) {
            out.push(entry.descriptor);
        }
    }
    out
}

/// Returns the complete versioned catalog of all 26 MCP tools exposed by `prompt2aws-mcp`.
pub fn registered_tools() -> Vec<McpToolDescriptor> {
    registered_tools_for(&ToolToolset::all())
}

/// Looks up a tool by exact name ONLY if enabled by `enabled` toolsets.
pub fn find_enabled_tool(name: &str, enabled: &BTreeSet<ToolToolset>) -> Option<RegisteredTool> {
    all_registered_tools().into_iter().find(|entry| {
        entry.descriptor.name == name && entry.toolsets.iter().any(|t| enabled.contains(t))
    })
}

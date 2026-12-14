//! Pure static catalog of known MCP toolsets, profiles, and tool metadata (`CM-3`).
//!
//! Zero OS, network, Tokio, SQLite, or filesystem dependencies (Gate 1 pure core).

/// Canonical MCP toolset identifiers accepted in `.prompt2aws/mcp-policy.yaml`.
pub const KNOWN_MCP_TOOLSETS: [&str; 5] = ["core", "workbench", "eca", "ai", "lifecycle"];

/// Canonical MCP tool visibility profiles matching `prompt2aws-mcp --profile` and `prompt2aws mcp-config --profile`.
pub const KNOWN_MCP_PROFILES: [&str; 5] = ["full", "minimal", "reviewer", "architect", "iac"];

/// Minimal profile tool IDs (10 tools; contains write-capable proposal/commit/create/export).
pub const MINIMAL_PROFILE_TOOL_IDS: [&str; 10] = [
    "p2a_list_documents",
    "p2a_create_document",
    "p2a_get_topology",
    "p2a_search_catalog",
    "p2a_validate_architecture",
    "p2a_propose_topology_patch",
    "p2a_commit_proposal",
    "p2a_render_preview_image",
    "p2a_export_architecture",
    "p2a_get_proposal",
];

/// Reviewer profile tool IDs (14 strictly read-only inspection/review tools).
pub const REVIEWER_PROFILE_TOOL_IDS: [&str; 14] = [
    "p2a_list_documents",
    "p2a_get_topology",
    "p2a_list_pages",
    "p2a_validate_architecture",
    "p2a_render_preview_image",
    "p2a_list_versions",
    "p2a_diff_version",
    "p2a_get_history_status",
    "p2a_list_proposals",
    "p2a_get_proposal",
    "p2a_review_architecture",
    "p2a_evaluate_guardrails",
    "p2a_estimate_pricing",
    "p2a_get_drift_report",
];

/// Architect profile tool IDs (21 tools for architecture design, import preview, AI synthesis, simulation, and review).
pub const ARCHITECT_PROFILE_TOOL_IDS: [&str; 21] = [
    "p2a_list_documents",
    "p2a_create_document",
    "p2a_get_topology",
    "p2a_list_pages",
    "p2a_propose_page_change",
    "p2a_search_catalog",
    "p2a_validate_architecture",
    "p2a_propose_topology_patch",
    "p2a_import_drawio_preview",
    "p2a_import_document_preview",
    "p2a_generate_architecture_preview",
    "p2a_distill_spec",
    "p2a_ask_architecture",
    "p2a_propose_ai_edit",
    "p2a_commit_proposal",
    "p2a_render_preview_image",
    "p2a_export_architecture",
    "p2a_estimate_pricing",
    "p2a_run_simulation",
    "p2a_review_architecture",
    "p2a_get_proposal",
];

/// IaC profile tool IDs (15 tools for IaC generation, offline validation, drift sync, and commit).
pub const IAC_PROFILE_TOOL_IDS: [&str; 15] = [
    "p2a_list_documents",
    "p2a_get_topology",
    "p2a_generate_terraform",
    "p2a_validate_iac",
    "p2a_import_iac_preview",
    "p2a_import_cloudformation_preview",
    "p2a_compare_sources",
    "p2a_propose_diagram_to_iac",
    "p2a_propose_iac_to_diagram",
    "p2a_get_drift_report",
    "p2a_list_workspace_iac_files",
    "p2a_compare_workspace_drift",
    "p2a_discover_preview",
    "p2a_get_proposal",
    "p2a_commit_proposal",
];

/// Static metadata entry for a registered MCP tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpToolPolicyMeta {
    pub name: &'static str,
    pub toolsets: &'static [&'static str],
    pub mutates_workspace_or_db: bool,
}

/// Complete sorted list of all 44 registered MCP tool names (`CM-2` / `CM-3` / `P2-2`).
pub const KNOWN_MCP_TOOLS: [&str; 44] = [
    "p2a_ask_architecture",
    "p2a_commit_proposal",
    "p2a_compare_sources",
    "p2a_compare_workspace_drift",
    "p2a_create_document",
    "p2a_diff_version",
    "p2a_discover_preview",
    "p2a_distill_spec",
    "p2a_duplicate_document",
    "p2a_estimate_pricing",
    "p2a_evaluate_guardrails",
    "p2a_export_architecture",
    "p2a_generate_architecture_preview",
    "p2a_generate_terraform",
    "p2a_get_drift_report",
    "p2a_get_history_status",
    "p2a_get_proposal",
    "p2a_get_topology",
    "p2a_import_cloudformation_preview",
    "p2a_import_document_preview",
    "p2a_import_drawio_preview",
    "p2a_import_iac_preview",
    "p2a_list_audit_events",
    "p2a_list_documents",
    "p2a_list_model_profiles",
    "p2a_list_pages",
    "p2a_list_proposals",
    "p2a_list_versions",
    "p2a_list_workspace_iac_files",
    "p2a_preview_finding_autofix",
    "p2a_propose_ai_edit",
    "p2a_propose_diagram_to_iac",
    "p2a_propose_iac_to_diagram",
    "p2a_propose_page_change",
    "p2a_propose_topology_patch",
    "p2a_render_layout_summary",
    "p2a_render_preview_image",
    "p2a_request_delete_document",
    "p2a_request_restore_version",
    "p2a_review_architecture",
    "p2a_run_simulation",
    "p2a_search_catalog",
    "p2a_validate_architecture",
    "p2a_validate_iac",
];

const fn tool(
    name: &'static str,
    toolsets: &'static [&'static str],
    mutates_workspace_or_db: bool,
) -> McpToolPolicyMeta {
    McpToolPolicyMeta {
        name,
        toolsets,
        mutates_workspace_or_db,
    }
}

/// Canonical metadata table pairing each of the 44 MCP tools with its toolset(s) and mutation flag.
pub const MCP_TOOL_CATALOG_META: [McpToolPolicyMeta; 44] = [
    tool("p2a_ask_architecture", &["ai"], false),
    tool("p2a_commit_proposal", &["core"], true),
    tool("p2a_compare_sources", &["eca"], true),
    tool("p2a_compare_workspace_drift", &["eca"], true),
    tool("p2a_create_document", &["workbench"], true),
    tool("p2a_diff_version", &["core"], false),
    tool("p2a_discover_preview", &["workbench"], true),
    tool("p2a_distill_spec", &["ai"], false),
    tool("p2a_duplicate_document", &["core"], true),
    tool("p2a_estimate_pricing", &["workbench"], false),
    tool("p2a_evaluate_guardrails", &["eca"], false),
    tool("p2a_export_architecture", &["core"], true),
    tool("p2a_generate_architecture_preview", &["core", "ai"], true),
    tool("p2a_generate_terraform", &["workbench"], false),
    tool("p2a_get_drift_report", &["eca"], false),
    tool("p2a_get_history_status", &["core"], false),
    tool("p2a_get_proposal", &["lifecycle"], false),
    tool("p2a_get_topology", &["core"], false),
    tool("p2a_import_cloudformation_preview", &["eca"], true),
    tool("p2a_import_document_preview", &["workbench"], true),
    tool("p2a_import_drawio_preview", &["workbench"], true),
    tool("p2a_import_iac_preview", &["eca"], true),
    tool("p2a_list_audit_events", &["lifecycle"], false),
    tool("p2a_list_documents", &["core"], false),
    tool("p2a_list_model_profiles", &["ai"], false),
    tool("p2a_list_pages", &["core"], false),
    tool("p2a_list_proposals", &["lifecycle"], false),
    tool("p2a_list_versions", &["core"], false),
    tool("p2a_list_workspace_iac_files", &["eca"], false),
    tool("p2a_preview_finding_autofix", &["eca"], true),
    tool("p2a_propose_ai_edit", &["ai"], true),
    tool("p2a_propose_diagram_to_iac", &["eca"], true),
    tool("p2a_propose_iac_to_diagram", &["eca"], true),
    tool("p2a_propose_page_change", &["core"], true),
    tool("p2a_propose_topology_patch", &["core"], true),
    tool("p2a_render_layout_summary", &["workbench"], false),
    tool("p2a_render_preview_image", &["core"], false),
    tool("p2a_request_delete_document", &["lifecycle"], true),
    tool("p2a_request_restore_version", &["core"], true),
    tool("p2a_review_architecture", &["eca"], false),
    tool("p2a_run_simulation", &["workbench"], false),
    tool("p2a_search_catalog", &["core"], false),
    tool("p2a_validate_architecture", &["core"], false),
    tool("p2a_validate_iac", &["eca"], false),
];

/// Returns `true` if `name` is one of the 5 canonical MCP toolsets.
pub fn is_known_mcp_toolset(name: &str) -> bool {
    KNOWN_MCP_TOOLSETS.contains(&name)
}

/// Returns `true` if `name` is one of the 5 canonical MCP visibility profiles.
pub fn is_known_mcp_profile(name: &str) -> bool {
    KNOWN_MCP_PROFILES.contains(&name)
}

/// Returns `true` if `name` is one of the 44 canonical MCP tool names.
pub fn is_known_mcp_tool(name: &str) -> bool {
    KNOWN_MCP_TOOLS.contains(&name)
}

/// Looks up static policy metadata for a canonical MCP tool name.
pub fn mcp_tool_meta(name: &str) -> Option<&'static McpToolPolicyMeta> {
    MCP_TOOL_CATALOG_META
        .iter()
        .find(|entry| entry.name == name)
}

/// Returns the static allowlist of tool IDs for a curated profile, or `None` for `"full"`.
pub fn profile_tool_ids(profile: &str) -> Option<&'static [&'static str]> {
    match profile {
        "full" => None,
        "minimal" => Some(&MINIMAL_PROFILE_TOOL_IDS),
        "reviewer" => Some(&REVIEWER_PROFILE_TOOL_IDS),
        "architect" => Some(&ARCHITECT_PROFILE_TOOL_IDS),
        "iac" => Some(&IAC_PROFILE_TOOL_IDS),
        _ => None,
    }
}

/// Returns `true` if `profile` permits tool `tool_name`.
pub fn profile_allows_tool(profile: &str, tool_name: &str) -> bool {
    match profile_tool_ids(profile) {
        None => is_known_mcp_tool(tool_name),
        Some(list) => list.contains(&tool_name),
    }
}

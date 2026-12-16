//! Inverted MCP tool policy catalog view (`S2-4`, `S3-5` SSOT).
//!
//! Derives tool metadata directly from `prompt2aws-mcp`'s single-source [`super::MCP_TOOL_REGISTRY`]
//! so adding or updating any tool touches one entry and `p2a-application` embeds zero `"p2a_*"` lists.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use p2a_application::{ToolCapabilityDescriptor, ToolCatalogView};

use super::profiles::ToolProfile;
use super::MCP_TOOL_REGISTRY;

/// Closed set of MCP workflow toolsets exposed by `prompt2aws-mcp`.
pub const KNOWN_MCP_TOOLSETS: [&str; 5] = ["core", "workbench", "eca", "ai", "lifecycle"];

/// Closed set of curated MCP visibility profiles exposed by `prompt2aws-mcp`.
pub const KNOWN_MCP_PROFILES: [&str; 5] = ["full", "minimal", "reviewer", "architect", "iac"];

/// Returns the shared immutable [`ToolCatalogView`] derived from `MCP_TOOL_REGISTRY`.
pub fn shared_policy_tool_catalog() -> &'static ToolCatalogView {
    static POLICY_CATALOG: OnceLock<ToolCatalogView> = OnceLock::new();
    POLICY_CATALOG.get_or_init(|| {
        let mut by_name: BTreeMap<String, ToolCapabilityDescriptor> = BTreeMap::new();
        for entry in MCP_TOOL_REGISTRY {
            let name = entry.name.to_string();
            let mutates = entry.mutates_workspace;
            let toolsets: BTreeSet<String> = entry
                .toolsets
                .iter()
                .map(|t| t.as_str().to_string())
                .collect();
            let profiles: BTreeSet<String> = entry
                .profiles
                .iter()
                .copied()
                .filter(|p| *p != ToolProfile::Full)
                .map(|p| p.as_str().to_string())
                .collect();
            by_name
                .entry(name.clone())
                .and_modify(|existing| {
                    existing.toolsets.extend(toolsets.iter().cloned());
                    existing.profiles.extend(profiles.iter().cloned());
                    existing.mutates_workspace_or_db |= mutates;
                })
                .or_insert(ToolCapabilityDescriptor {
                    name,
                    toolsets,
                    profiles,
                    mutates_workspace_or_db: mutates,
                });
        }
        ToolCatalogView::new(
            KNOWN_MCP_TOOLSETS,
            KNOWN_MCP_PROFILES,
            ToolProfile::Full.as_str(),
            by_name.into_values().collect(),
        )
    })
}

/// Returns an owned [`ToolCatalogView`] snapshot for policy validation and intersection (`S2-4`).
pub fn policy_tool_catalog() -> ToolCatalogView {
    shared_policy_tool_catalog().clone()
}

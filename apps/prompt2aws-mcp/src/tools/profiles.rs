//! Context-saving MCP `--profile` definitions and inverted tool policy catalog (`M2-2`, `S3-5`, `S2-4`).
//!
//! Profiles act strictly as a UX discovery/allowlist filter intersected with `--toolsets`
//! (`effective = profile ∩ toolsets`). They NEVER grant permissions or bypass `--read-only`,
//! workspace boundaries, or the Human Approval Gate.
//!
//! Profile membership is declared exclusively on [`crate::tools::MCP_TOOL_REGISTRY`] entries.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use p2a_application::{ToolCapabilityDescriptor, ToolCatalogView};

pub use super::types::{parse_tool_profile, ToolProfile};
use super::MCP_TOOL_REGISTRY;

/// Closed set of MCP workflow toolsets exposed by `prompt2aws-mcp`.
pub const KNOWN_MCP_TOOLSETS: [&str; 5] = ["core", "workbench", "eca", "ai", "lifecycle"];

/// Closed set of curated MCP visibility profiles exposed by `prompt2aws-mcp`.
pub const KNOWN_MCP_PROFILES: [&str; 5] = ["full", "minimal", "reviewer", "architect", "iac"];

/// Returns ordered tool names belonging to `profile`, derived from `MCP_TOOL_REGISTRY`.
pub fn profile_tool_names(profile: ToolProfile) -> Vec<&'static str> {
    MCP_TOOL_REGISTRY
        .iter()
        .filter(|entry| profile == ToolProfile::Full || entry.profiles.contains(&profile))
        .map(|entry| entry.name)
        .collect()
}

/// Returns `true` when `name` is permitted by `profile` in `MCP_TOOL_REGISTRY`.
pub fn profile_allows_tool(profile: ToolProfile, name: &str) -> bool {
    if profile == ToolProfile::Full {
        return true;
    }
    crate::tools::find_tool_entry(name).is_some_and(|entry| entry.profiles.contains(&profile))
}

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

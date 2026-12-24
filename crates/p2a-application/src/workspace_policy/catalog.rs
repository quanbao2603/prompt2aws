//! Pure capability descriptors and tool catalog views for workspace MCP policy evaluation (`S2-4`).
//!
//! Completely agnostic of specific inbound tool names (`0` hardcoded `"p2a_*"` lists here):
//! inbound entrypoints (`prompt2aws-mcp`, `prompt2aws-cli`) construct and inject a
//! [`ToolCatalogView`] describing their registered tools, toolsets, and visibility profiles.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Pure descriptor of an inbound tool's policy capabilities (`S2-4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCapabilityDescriptor {
    pub name: String,
    pub toolsets: BTreeSet<String>,
    /// Named visibility profiles (other than `full`) that include this tool.
    pub profiles: BTreeSet<String>,
    pub mutates_workspace_or_db: bool,
}

/// Caller-injected tool catalog view used by [`crate::workspace_policy::WorkspacePolicyService`]
/// to validate and intersect `.prompt2aws/mcp-policy.yaml` without DIP leaks (`S2-4`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCatalogView {
    pub known_toolsets: BTreeSet<String>,
    pub known_profiles: BTreeSet<String>,
    pub full_profile_name: String,
    pub tools: Vec<ToolCapabilityDescriptor>,
}

impl ToolCatalogView {
    /// Builds a [`ToolCatalogView`] cleanly from known toolset names, profile names,
    /// full-profile identifier, and per-tool capability descriptors.
    pub fn new(
        known_toolsets: impl IntoIterator<Item = impl Into<String>>,
        known_profiles: impl IntoIterator<Item = impl Into<String>>,
        full_profile_name: impl Into<String>,
        tools: Vec<ToolCapabilityDescriptor>,
    ) -> Self {
        Self {
            known_toolsets: known_toolsets.into_iter().map(Into::into).collect(),
            known_profiles: known_profiles.into_iter().map(Into::into).collect(),
            full_profile_name: full_profile_name.into(),
            tools,
        }
    }

    pub fn is_known_toolset(&self, name: &str) -> bool {
        self.known_toolsets.contains(name)
    }

    pub fn is_known_profile(&self, name: &str) -> bool {
        self.known_profiles.contains(name)
    }

    pub fn is_known_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.name == name)
    }

    pub fn tool_meta(&self, name: &str) -> Option<&ToolCapabilityDescriptor> {
        self.tools.iter().find(|t| t.name == name)
    }

    /// Returns `true` if `profile` permits `tool_name` in this catalog view.
    pub fn profile_allows_tool(&self, profile: &str, tool_name: &str) -> bool {
        let Some(tool) = self.tool_meta(tool_name) else {
            return false;
        };
        if profile == self.full_profile_name {
            return true;
        }
        tool.profiles.contains(profile)
    }
}

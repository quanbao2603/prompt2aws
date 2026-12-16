//! Context-saving MCP `--profile` definitions (`M2-2`, `S3-5`).
//!
//! Profiles act strictly as a UX discovery/allowlist filter intersected with `--toolsets`
//! (`effective = profile ∩ toolsets`). They NEVER grant permissions or bypass `--read-only`,
//! workspace boundaries, or the Human Approval Gate.
//!
//! Profile membership is declared exclusively on [`crate::tools::MCP_TOOL_REGISTRY`] entries.

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// Pre-curated MCP tool profile (`--profile <full|minimal|reviewer|architect|iac>`).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    ValueEnum,
    Default,
)]
#[serde(rename_all = "lowercase")]
pub enum ToolProfile {
    /// Complete registry resolved dynamically from `MCP_TOOL_REGISTRY`.
    #[default]
    Full,
    /// Minimal design/patch/export workflow (includes write-capable proposal/commit/create/export;
    /// NOT a read-only profile; still enforces `--read-only` and human approval gates).
    Minimal,
    /// Strictly audited read-only review/inspection profile (zero `MutatesWorkspaceOrDb` tools).
    Reviewer,
    /// Architecture design, AI synthesis, layout/simulation/pricing, and proposal workflow.
    Architect,
    /// IaC generation, static validation, import, drift comparison/sync, and proposal commit.
    Iac,
}

impl ToolProfile {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Minimal => "minimal",
            Self::Reviewer => "reviewer",
            Self::Architect => "architect",
            Self::Iac => "iac",
        }
    }

    /// Returns ordered tool names belonging to this profile, derived from `MCP_TOOL_REGISTRY`.
    pub fn tool_names(self) -> Vec<&'static str> {
        crate::tools::MCP_TOOL_REGISTRY
            .iter()
            .filter(|entry| self == Self::Full || entry.profiles.contains(&self))
            .map(|entry| entry.name)
            .collect()
    }

    /// Returns `true` when `name` is permitted by this profile in `MCP_TOOL_REGISTRY`.
    pub fn allows_tool(self, name: &str) -> bool {
        if self == Self::Full {
            return true;
        }
        crate::tools::find_tool_entry(name).is_some_and(|entry| entry.profiles.contains(&self))
    }
}

/// Parses `--profile <full|minimal|reviewer|architect|iac>`.
pub fn parse_tool_profile(raw: &str) -> Result<ToolProfile, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "full" => Ok(ToolProfile::Full),
        "minimal" => Ok(ToolProfile::Minimal),
        "reviewer" => Ok(ToolProfile::Reviewer),
        "architect" => Ok(ToolProfile::Architect),
        "iac" => Ok(ToolProfile::Iac),
        other => Err(format!(
            "unknown --profile '{other}'; expected one of: full, minimal, reviewer, architect, iac"
        )),
    }
}

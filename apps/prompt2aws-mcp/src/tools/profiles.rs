//! Context-saving MCP `--profile` definitions (`M2-2`).
//!
//! Profiles act strictly as a UX discovery/allowlist filter intersected with `--toolsets`
//! (`effective = profile ∩ toolsets`). They NEVER grant permissions or bypass `--read-only`,
//! workspace boundaries, or the Human Approval Gate.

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
    /// Complete registry resolved dynamically (`all_registered_tools()`).
    #[default]
    Full,
    /// Minimal design/patch/export workflow (includes write-capable proposal/commit/create/export;
    /// NOT a read-only profile; still enforces `--read-only` and human approval gates).
    Minimal,
    /// Strictly audited 14-tool read-only review/inspection profile (zero `MutatesWorkspaceOrDb` tools).
    Reviewer,
    /// Architecture design, AI synthesis, layout/simulation/pricing, and proposal workflow (19 tools).
    Architect,
    /// IaC generation, static validation, import, drift comparison/sync, and proposal commit (15 tools).
    Iac,
}

/// 10 tools for minimal diagram design, validation, preview, proposal/commit, and export.
/// Note: contains write-capable tools; NOT read-only.
pub const MINIMAL_PROFILE_TOOLS: &[&str] = &[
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

/// Audited 14 strictly `ReadOnlyCompute` tools for architecture/security/cost/drift review.
/// Excludes ALL mutating tools (including `p2a_compare_sources` and `p2a_compare_workspace_drift`
/// which persist proposals to `runtime_runs`).
pub const REVIEWER_PROFILE_TOOLS: &[&str] = &[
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

/// 21 tools for AI-assisted and manual architecture design, import preview, pricing, simulation, and review.
pub const ARCHITECT_PROFILE_TOOLS: &[&str] = &[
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

/// 15 tools for IaC generation, offline validation, import previews, drift analysis/sync, and commit.
pub const IAC_PROFILE_TOOLS: &[&str] = &[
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

    /// Exact static allowlist for curated profiles, or `None` for `Full` (dynamic registry).
    pub const fn tool_ids(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Full => None,
            Self::Minimal => Some(MINIMAL_PROFILE_TOOLS),
            Self::Reviewer => Some(REVIEWER_PROFILE_TOOLS),
            Self::Architect => Some(ARCHITECT_PROFILE_TOOLS),
            Self::Iac => Some(IAC_PROFILE_TOOLS),
        }
    }

    pub fn allows_tool(self, name: &str) -> bool {
        match self.tool_ids() {
            None => true,
            Some(list) => list.contains(&name),
        }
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

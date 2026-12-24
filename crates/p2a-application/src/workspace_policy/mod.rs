//! Pure workspace-local `.prompt2aws/mcp-policy.yaml` contract, validation, intersection,
//! and preset renderers (`CM-3` / `C3-2` / `M3-2`).
//!
//! Zero filesystem, OS, network, Tokio, or SQLite dependencies (Gate 1 pure core).
//! Note: `.prompt2aws/` is gitignored; this policy is strictly workspace-local (never a tracked
//! repository/team/CI policy), and `governance.monthly_budget_usd` is explicitly advisory-only.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub(crate) mod audit_trail;
pub mod catalog;
mod glob;
mod intersect;
pub(crate) mod policy;
mod presets;
pub(crate) mod release_update;
pub(crate) mod runtime_descriptor;
pub mod service;
pub(crate) mod workspace_watch;

pub use self::catalog::{ToolCapabilityDescriptor, ToolCatalogView};
pub use self::glob::export_path_matches_globs;
pub use self::intersect::{
    effective_monthly_budget_usd, enforce_governance_fail_on, intersect_mcp_policy_with_catalog,
    resolve_effective_monthly_budget_usd, validate_monthly_budget_usd, EffectiveMcpPolicy,
    McpPolicyRequest,
};
pub use self::presets::{build_policy_preset_spec, render_policy_preset_yaml};
pub use self::service::{StickyPolicySnapshot, StickyPolicyStatus, WorkspacePolicyService};

use self::glob::{normalize_workspace_relative_path, validate_export_glob_pattern};
use crate::ApplicationError;

/// Supported `.prompt2aws/mcp-policy.yaml` schema version (`1`).
pub const WORKSPACE_POLICY_SCHEMA_VERSION: u32 = 1;
/// Workspace-relative path for the local MCP/governance policy file.
pub const WORKSPACE_POLICY_REL_PATH: &str = ".prompt2aws/mcp-policy.yaml";
/// Maximum UTF-8 byte size accepted for `.prompt2aws/mcp-policy.yaml` (`512 KiB`).
pub const MAX_WORKSPACE_POLICY_BYTES: usize = 512 * 1024;
/// Explicit reminder that `governance.monthly_budget_usd` is NOT enforced at runtime.
pub const MONTHLY_BUDGET_ADVISORY_MODE: &str = "advisory_only";
/// Compile-time truth flag: `governance.monthly_budget_usd` is never enforced as spend reservation.
pub const MONTHLY_BUDGET_ENFORCED: bool = false;

/// Closed severity threshold enum for `governance.fail_on` (`none < critical < high < medium < low`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GovernanceFailOn {
    None,
    Critical,
    High,
    Medium,
    Low,
}

impl GovernanceFailOn {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ApplicationError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "critical" => Ok(Self::Critical),
            "high" => Ok(Self::High),
            "medium" => Ok(Self::Medium),
            "low" => Ok(Self::Low),
            other => Err(ApplicationError::InvalidInput {
                code: "INVALID_GOVERNANCE_FAIL_ON",
                message: format!(
                    "unknown governance fail_on '{other}'; expected one of: none, critical, high, medium, low"
                ),
            }),
        }
    }

    /// Returns `true` when `self` is at least as strict as `policy_min`.
    pub fn is_at_least_as_strict_as(self, policy_min: Self) -> bool {
        self >= policy_min
    }

    /// Returns the stricter of two thresholds.
    pub fn strictest(a: Self, b: Self) -> Self {
        a.max(b)
    }

    /// Returns `true` when an `"open"` finding's severity meets or exceeds `self`.
    pub fn finding_meets_threshold(self, status: &str, severity: &str) -> bool {
        if status != "open" {
            return false;
        }
        match self {
            Self::None => false,
            Self::Critical => severity == "critical",
            Self::High => matches!(severity, "critical" | "high"),
            Self::Medium => matches!(severity, "critical" | "high" | "medium"),
            Self::Low => matches!(severity, "critical" | "high" | "medium" | "low"),
        }
    }

    /// Returns `true` if any open finding in `review` meets or exceeds `self`.
    pub fn review_fails_threshold(
        self,
        review: &p2a_well_architected::ArchitectureReviewReport,
    ) -> bool {
        review
            .findings
            .iter()
            .any(|f| self.finding_meets_threshold(f.status.as_str(), f.severity.as_str()))
    }
}

/// Built-in `.prompt2aws/mcp-policy.yaml` starter presets for `prompt2aws policy init`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkspacePolicyPreset {
    StrictReadonly,
    CiBalanced,
}

impl WorkspacePolicyPreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StrictReadonly => "strict-readonly",
            Self::CiBalanced => "ci-balanced",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ApplicationError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "strict-readonly" | "strict_readonly" => Ok(Self::StrictReadonly),
            "ci-balanced" | "ci_balanced" => Ok(Self::CiBalanced),
            other => Err(ApplicationError::InvalidInput {
                code: "INVALID_POLICY_PRESET",
                message: format!(
                    "unknown workspace policy preset '{other}'; expected strict-readonly or ci-balanced"
                ),
            }),
        }
    }
}

/// Top-level `.prompt2aws/mcp-policy.yaml` contract (`schema_version: 1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePolicySpec {
    pub schema_version: u32,
    #[serde(default)]
    pub mcp: McpWorkspacePolicy,
    #[serde(default)]
    pub governance: GovernanceWorkspacePolicy,
    #[serde(default)]
    pub cli: CliWorkspacePolicy,
}

/// MCP ceiling section inside `.prompt2aws/mcp-policy.yaml` (can only restrict, never widen).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpWorkspacePolicy {
    #[serde(default)]
    pub enforce_read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_toolsets: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_profiles: Option<Vec<String>>,
    #[serde(default)]
    pub denied_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_export_globs: Option<Vec<String>>,
}

/// Governance policy section inside `.prompt2aws/mcp-policy.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GovernanceWorkspacePolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_waivers_file: Option<String>,
    /// Deferred/advisory budget figure only; NEVER enforced for runtime spend blocking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_on: Option<GovernanceFailOn>,
    #[serde(default)]
    pub fail_on_expired_waivers: bool,
}

/// CLI policy preferences inside `.prompt2aws/mcp-policy.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliWorkspacePolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_profile: Option<String>,
    #[serde(default)]
    pub use_workspace_policy_by_default: bool,
}

impl WorkspacePolicySpec {
    /// Parses `.prompt2aws/mcp-policy.yaml` strictly against an optional injected [`ToolCatalogView`].
    pub fn parse_yaml_with_catalog(
        raw: &str,
        catalog: Option<&ToolCatalogView>,
    ) -> Result<Self, ApplicationError> {
        if raw.len() > MAX_WORKSPACE_POLICY_BYTES {
            return Err(ApplicationError::InvalidInput {
                code: "POLICY_FILE_TOO_LARGE",
                message: format!(
                    "workspace policy payload ({} bytes) exceeds maximum {MAX_WORKSPACE_POLICY_BYTES} bytes",
                    raw.len()
                ),
            });
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_POLICY_FORMAT",
                message: "workspace policy file must not be empty".to_string(),
            });
        }
        if raw.contains('\0') {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_POLICY_FORMAT",
                message: "workspace policy must not contain NUL bytes".to_string(),
            });
        }

        let yaml_opts = serde_saphyr::options! {
            duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
            strict_booleans: true,
            budget: serde_saphyr::budget! {
                max_depth: 32,
                max_documents: 1,
            },
        };
        let yaml_val: serde_json::Value =
            serde_saphyr::from_str_with_options(trimmed, yaml_opts.clone()).map_err(|err| {
                ApplicationError::InvalidInput {
                    code: "INVALID_POLICY_FORMAT",
                    message: format!("failed parsing workspace policy YAML: {err}"),
                }
            })?;
        if !yaml_val.is_object() {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_POLICY_FORMAT",
                message: "workspace policy root must be a YAML mapping".to_string(),
            });
        }

        let mut spec: Self =
            serde_saphyr::from_str_with_options(trimmed, yaml_opts).map_err(|err| {
                ApplicationError::InvalidInput {
                    code: "INVALID_POLICY_FORMAT",
                    message: format!("invalid workspace policy fields: {err}"),
                }
            })?;
        spec.validate_and_normalize(catalog)?;
        Ok(spec)
    }

    /// Validates all schema invariants against an optional injected [`ToolCatalogView`] without I/O.
    pub fn validate_with_catalog(
        &self,
        catalog: Option<&ToolCatalogView>,
    ) -> Result<(), ApplicationError> {
        self.clone().validate_and_normalize(catalog)
    }

    /// Always returns `false`: `governance.monthly_budget_usd` is explicitly advisory-only.
    pub fn is_monthly_budget_enforced(&self) -> bool {
        MONTHLY_BUDGET_ENFORCED
    }

    /// Returns an explicit advisory note whenever `governance.monthly_budget_usd` is configured.
    pub fn monthly_budget_advisory_note(&self) -> Option<&'static str> {
        self.governance.monthly_budget_usd.map(|_| {
            "governance.monthly_budget_usd is advisory/deferred only and is NOT enforced for spend blocking or reservation"
        })
    }

    fn validate_and_normalize(
        &mut self,
        catalog: Option<&ToolCatalogView>,
    ) -> Result<(), ApplicationError> {
        if self.schema_version != WORKSPACE_POLICY_SCHEMA_VERSION {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_POLICY_SCHEMA_VERSION",
                message: format!(
                    "unsupported workspace policy schema_version {}; expected {WORKSPACE_POLICY_SCHEMA_VERSION}",
                    self.schema_version
                ),
            });
        }

        if let Some(ref toolsets) = self.mcp.allowed_toolsets {
            let mut seen = BTreeSet::new();
            for ts in toolsets {
                if ts.trim().is_empty() || catalog.is_some_and(|cat| !cat.is_known_toolset(ts)) {
                    let expected = catalog
                        .map(|c| {
                            c.known_toolsets
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    return Err(ApplicationError::InvalidInput {
                        code: "UNKNOWN_POLICY_TOOLSET",
                        message: format!(
                            "unknown toolset '{ts}' in mcp.allowed_toolsets; expected one of: {expected}"
                        ),
                    });
                }
                if !seen.insert(ts.clone()) {
                    return Err(ApplicationError::InvalidInput {
                        code: "DUPLICATE_POLICY_TOOLSET",
                        message: format!("duplicate toolset '{ts}' in mcp.allowed_toolsets"),
                    });
                }
            }
        }

        if let Some(ref profiles) = self.mcp.allowed_profiles {
            let mut seen = BTreeSet::new();
            for prof in profiles {
                if prof.trim().is_empty() || catalog.is_some_and(|cat| !cat.is_known_profile(prof))
                {
                    let expected = catalog
                        .map(|c| {
                            c.known_profiles
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    return Err(ApplicationError::InvalidInput {
                        code: "UNKNOWN_POLICY_PROFILE",
                        message: format!(
                            "unknown profile '{prof}' in mcp.allowed_profiles; expected one of: {expected}"
                        ),
                    });
                }
                if !seen.insert(prof.clone()) {
                    return Err(ApplicationError::InvalidInput {
                        code: "DUPLICATE_POLICY_PROFILE",
                        message: format!("duplicate profile '{prof}' in mcp.allowed_profiles"),
                    });
                }
            }
        }

        let mut seen_denied = BTreeSet::new();
        for tool in &self.mcp.denied_tools {
            if tool.trim().is_empty() || catalog.is_some_and(|cat| !cat.is_known_tool(tool)) {
                return Err(ApplicationError::InvalidInput {
                    code: "UNKNOWN_POLICY_TOOL",
                    message: format!("unknown MCP tool '{tool}' in mcp.denied_tools"),
                });
            }
            if !seen_denied.insert(tool.clone()) {
                return Err(ApplicationError::InvalidInput {
                    code: "DUPLICATE_POLICY_DENIED_TOOL",
                    message: format!("duplicate MCP tool '{tool}' in mcp.denied_tools"),
                });
            }
        }

        if let Some(ref globs) = self.mcp.allowed_export_globs {
            let mut seen_globs = BTreeSet::new();
            for glob in globs {
                validate_export_glob_pattern(glob)?;
                if !seen_globs.insert(glob.clone()) {
                    return Err(ApplicationError::InvalidInput {
                        code: "DUPLICATE_POLICY_EXPORT_GLOB",
                        message: format!("duplicate glob '{glob}' in mcp.allowed_export_globs"),
                    });
                }
            }
        }

        if let Some(ref waivers_path) = self.governance.default_waivers_file {
            let clean = normalize_workspace_relative_path(
                waivers_path,
                "governance.default_waivers_file",
                true,
            )?;
            self.governance.default_waivers_file = Some(clean);
        }

        if let Some(usd) = self.governance.monthly_budget_usd {
            if !usd.is_finite() || usd < 0.0 {
                return Err(ApplicationError::InvalidInput {
                    code: "INVALID_POLICY_BUDGET",
                    message: "governance.monthly_budget_usd must be a finite non-negative number"
                        .to_string(),
                });
            }
        }

        if let Some(ref default_prof) = self.cli.default_profile {
            if default_prof.trim().is_empty()
                || catalog.is_some_and(|cat| !cat.is_known_profile(default_prof))
            {
                let expected = catalog
                    .map(|c| {
                        c.known_profiles
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                return Err(ApplicationError::InvalidInput {
                    code: "UNKNOWN_POLICY_PROFILE",
                    message: format!(
                        "unknown profile '{default_prof}' in cli.default_profile; expected one of: {expected}"
                    ),
                });
            }
            if let Some(ref allowed) = self.mcp.allowed_profiles {
                if !allowed.iter().any(|p| p == default_prof) {
                    return Err(ApplicationError::InvalidInput {
                        code: "CONFLICTING_POLICY_PROFILE",
                        message: format!(
                            "cli.default_profile '{default_prof}' is not permitted by mcp.allowed_profiles"
                        ),
                    });
                }
            }
        }

        Ok(())
    }
}

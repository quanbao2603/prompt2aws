//! Fail-closed workspace MCP/governance policy intersection and preset YAML renderers (`CM-3`).
//!
//! Zero filesystem, OS, network, Tokio, or SQLite dependencies (Gate 1 pure core).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::workspace_policy::{
    CliWorkspacePolicy, GovernanceFailOn, GovernanceWorkspacePolicy, McpWorkspacePolicy,
    WorkspacePolicyPreset, WorkspacePolicySpec, MONTHLY_BUDGET_ENFORCED,
    WORKSPACE_POLICY_SCHEMA_VERSION,
};
use crate::workspace_policy_catalog::{
    is_known_mcp_profile, is_known_mcp_tool, is_known_mcp_toolset, mcp_tool_meta,
    profile_allows_tool, KNOWN_MCP_TOOLSETS, MCP_TOOL_CATALOG_META,
};
use crate::workspace_policy_glob::{export_path_matches_globs, normalize_workspace_relative_path};
use crate::ApplicationError;

/// Caller-requested (CLI/server startup) MCP parameters before workspace policy narrowing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPolicyRequest {
    pub read_only: bool,
    pub profile: String,
    pub toolsets: BTreeSet<String>,
    pub denied_tools: BTreeSet<String>,
}

impl McpPolicyRequest {
    pub fn default_unrestricted() -> Self {
        Self {
            read_only: false,
            profile: "full".to_string(),
            toolsets: KNOWN_MCP_TOOLSETS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            denied_tools: BTreeSet::new(),
        }
    }
}

/// Fail-closed intersected MCP policy ceiling computed by `intersect_mcp_policy`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectiveMcpPolicy {
    pub policy_applied: bool,
    pub read_only: bool,
    pub allow_mutations: bool,
    pub allowed_profiles: BTreeSet<String>,
    pub allowed_toolsets: BTreeSet<String>,
    pub denied_tools: BTreeSet<String>,
    /// Effective tool IDs surviving `allowed_profiles ∩ allowed_toolsets − denied_tools`.
    pub effective_tools: BTreeSet<String>,
    /// `None` = unrestricted inside workspace root; `Some(globs)` = must match a glob (`Some([])` denies all).
    pub allowed_export_globs: Option<Vec<String>>,
    pub default_waivers_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_monthly_budget_usd: Option<f64>,
    pub governance_fail_on: Option<GovernanceFailOn>,
    pub fail_on_expired_waivers: bool,
    pub monthly_budget_advisory_only: bool,
    pub monthly_budget_enforced: bool,
}

impl EffectiveMcpPolicy {
    /// Fail-closed empty policy exposing zero tools and disabling mutations (`M-P1-3`).
    pub fn fail_closed_empty() -> Self {
        Self {
            policy_applied: false,
            read_only: true,
            allow_mutations: false,
            allowed_profiles: BTreeSet::new(),
            allowed_toolsets: BTreeSet::new(),
            denied_tools: BTreeSet::new(),
            effective_tools: BTreeSet::new(),
            allowed_export_globs: Some(Vec::new()),
            default_waivers_file: None,
            governance_monthly_budget_usd: None,
            governance_fail_on: None,
            fail_on_expired_waivers: true,
            monthly_budget_advisory_only: true,
            monthly_budget_enforced: MONTHLY_BUDGET_ENFORCED,
        }
    }

    /// Returns `true` if `tool_name` is visible in `tools/list` under the intersected policy.
    pub fn is_tool_visible(&self, tool_name: &str) -> bool {
        self.effective_tools.contains(tool_name)
    }

    /// Returns `true` if `tool_name` is both visible AND permitted under `allow_mutations`.
    pub fn is_tool_callable(&self, tool_name: &str) -> bool {
        if !self.effective_tools.contains(tool_name) {
            return false;
        }
        if !self.allow_mutations
            && mcp_tool_meta(tool_name).is_some_and(|m| m.mutates_workspace_or_db)
        {
            return false;
        }
        true
    }

    /// Normalizes `rel_path` and checks `allowed_export_globs` (failing closed with `PATH_POLICY_BLOCKED`).
    pub fn check_export_path(&self, rel_path: &str) -> Result<String, ApplicationError> {
        let normalized = normalize_workspace_relative_path(rel_path, "export path", true)?;
        if let Some(ref globs) = self.allowed_export_globs {
            if !export_path_matches_globs(&normalized, globs)? {
                return Err(ApplicationError::InvalidInput {
                    code: "PATH_POLICY_BLOCKED",
                    message: format!(
                        "export path '{normalized}' is outside workspace policy mcp.allowed_export_globs"
                    ),
                });
            }
        }
        Ok(normalized)
    }
}

/// Computes the fail-closed effective MCP ceiling by intersecting CLI/server startup flags
/// with optional `.prompt2aws/mcp-policy.yaml`.
///
/// Invariants:
/// - `read_only = request.read_only || policy.mcp.enforce_read_only` (`allow_mutations = !read_only`)
/// - `allowed_toolsets = request.toolsets ∩ policy.mcp.allowed_toolsets` (empty => fail closed)
/// - `allowed_profiles`: policy narrows `"full"`, rejects disallowed explicit non-`"full"` profile, fails closed on `[]`
/// - `denied_tools = request.denied_tools ∪ policy.mcp.denied_tools`
/// - `effective_tools` empty => fail closed
pub fn intersect_mcp_policy(
    request: &McpPolicyRequest,
    policy: Option<&WorkspacePolicySpec>,
) -> Result<EffectiveMcpPolicy, ApplicationError> {
    validate_policy_request(request)?;
    if let Some(spec) = policy {
        spec.validate()?;
    }

    let read_only = request.read_only || policy.is_some_and(|p| p.mcp.enforce_read_only);
    let allow_mutations = !read_only;

    let allowed_toolsets = intersect_toolsets(request, policy)?;
    let allowed_profiles = intersect_profiles(request, policy)?;

    let mut denied_tools = request.denied_tools.clone();
    if let Some(spec) = policy {
        for tool in &spec.mcp.denied_tools {
            denied_tools.insert(tool.clone());
        }
    }

    let mut effective_tools = BTreeSet::new();
    for meta in MCP_TOOL_CATALOG_META {
        if denied_tools.contains(meta.name) {
            continue;
        }
        let toolset_ok = meta
            .toolsets
            .iter()
            .any(|ts| allowed_toolsets.contains(*ts));
        if !toolset_ok {
            continue;
        }
        let profile_ok = allowed_profiles
            .iter()
            .any(|prof| profile_allows_tool(prof, meta.name));
        if profile_ok {
            effective_tools.insert(meta.name.to_string());
        }
    }
    if effective_tools.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "POLICY_INTERSECTION_EMPTY",
            message: "effective MCP tool intersection is empty after policy filters (fail-closed)"
                .to_string(),
        });
    }

    Ok(EffectiveMcpPolicy {
        policy_applied: policy.is_some(),
        read_only,
        allow_mutations,
        allowed_profiles,
        allowed_toolsets,
        denied_tools,
        effective_tools,
        allowed_export_globs: policy.and_then(|p| p.mcp.allowed_export_globs.clone()),
        default_waivers_file: policy.and_then(|p| p.governance.default_waivers_file.clone()),
        governance_monthly_budget_usd: policy.and_then(|p| p.governance.monthly_budget_usd),
        governance_fail_on: policy.and_then(|p| p.governance.fail_on),
        fail_on_expired_waivers: policy.is_some_and(|p| p.governance.fail_on_expired_waivers),
        monthly_budget_advisory_only: true,
        monthly_budget_enforced: MONTHLY_BUDGET_ENFORCED,
    })
}

fn validate_policy_request(request: &McpPolicyRequest) -> Result<(), ApplicationError> {
    if !is_known_mcp_profile(&request.profile) {
        return Err(ApplicationError::InvalidInput {
            code: "UNKNOWN_POLICY_PROFILE",
            message: format!("unknown requested MCP profile '{}'", request.profile),
        });
    }
    if request.toolsets.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "POLICY_INTERSECTION_EMPTY",
            message: "requested MCP toolsets must not be empty".to_string(),
        });
    }
    for ts in &request.toolsets {
        if !is_known_mcp_toolset(ts) {
            return Err(ApplicationError::InvalidInput {
                code: "UNKNOWN_POLICY_TOOLSET",
                message: format!("unknown requested MCP toolset '{ts}'"),
            });
        }
    }
    for tool in &request.denied_tools {
        if !is_known_mcp_tool(tool) {
            return Err(ApplicationError::InvalidInput {
                code: "UNKNOWN_POLICY_TOOL",
                message: format!("unknown denied MCP tool '{tool}'"),
            });
        }
    }
    Ok(())
}

fn intersect_toolsets(
    request: &McpPolicyRequest,
    policy: Option<&WorkspacePolicySpec>,
) -> Result<BTreeSet<String>, ApplicationError> {
    let allowed: BTreeSet<String> = match policy.and_then(|p| p.mcp.allowed_toolsets.as_ref()) {
        Some(policy_ts) => request
            .toolsets
            .iter()
            .filter(|ts| policy_ts.iter().any(|p| p == *ts))
            .cloned()
            .collect(),
        None => request.toolsets.clone(),
    };
    if allowed.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "POLICY_INTERSECTION_EMPTY",
            message: "effective MCP toolset intersection is empty (fail-closed)".to_string(),
        });
    }
    Ok(allowed)
}

fn intersect_profiles(
    request: &McpPolicyRequest,
    policy: Option<&WorkspacePolicySpec>,
) -> Result<BTreeSet<String>, ApplicationError> {
    match policy.and_then(|p| p.mcp.allowed_profiles.as_ref()) {
        Some(policy_profiles) => {
            if policy_profiles.is_empty() {
                return Err(ApplicationError::InvalidInput {
                    code: "POLICY_INTERSECTION_EMPTY",
                    message: "workspace policy mcp.allowed_profiles is empty (fail-closed)"
                        .to_string(),
                });
            }
            if request.profile == "full" {
                Ok(policy_profiles.iter().cloned().collect())
            } else if policy_profiles.iter().any(|p| p == &request.profile) {
                Ok(BTreeSet::from([request.profile.clone()]))
            } else {
                Err(ApplicationError::InvalidInput {
                    code: "POLICY_PROFILE_DENIED",
                    message: format!(
                        "requested MCP profile '{}' is not permitted by workspace policy ({})",
                        request.profile,
                        policy_profiles.join(", ")
                    ),
                })
            }
        }
        None => Ok(BTreeSet::from([request.profile.clone()])),
    }
}

/// Validates an optional monthly USD budget ceiling (finite, non-negative; `0.0` is valid).
pub fn validate_monthly_budget_usd(budget: Option<f64>) -> Result<Option<f64>, ApplicationError> {
    if let Some(usd) = budget {
        if !usd.is_finite() || usd < 0.0 {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_POLICY_BUDGET",
                message: "monthly_budget_usd must be a finite non-negative USD/month number"
                    .to_string(),
            });
        }
    }
    Ok(budget)
}

/// Shared pure ceiling intersection (`CORE-P1-5`): never allows a request to widen `policy_budget`.
///
/// Invalid (`NaN`, infinite, negative) inputs are filtered out; callers at ingress boundaries
/// should use [`resolve_effective_monthly_budget_usd`] to reject invalid inputs explicitly.
pub fn effective_monthly_budget_usd(
    policy_budget: Option<f64>,
    request_budget: Option<f64>,
) -> Option<f64> {
    let policy_clean = policy_budget.filter(|v| v.is_finite() && *v >= 0.0);
    let req_clean = request_budget.filter(|v| v.is_finite() && *v >= 0.0);
    match (policy_clean, req_clean) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Validates both `policy_budget` and `request_budget` and returns the tightened effective ceiling (`CORE-P1-5`).
pub fn resolve_effective_monthly_budget_usd(
    policy_budget: Option<f64>,
    request_budget: Option<f64>,
) -> Result<Option<f64>, ApplicationError> {
    let policy_clean = validate_monthly_budget_usd(policy_budget)?;
    let req_clean = validate_monthly_budget_usd(request_budget)?;
    Ok(effective_monthly_budget_usd(policy_clean, req_clean))
}

/// Enforces `governance.fail_on` ceiling when `--use-workspace-policy` is active:
/// explicit CLI `--fail-on` must be at least as strict as `policy_min` (`cli >= policy_min`),
/// while omitted CLI `--fail-on` adopts `policy_min` (or `None` if neither is set).
pub fn enforce_governance_fail_on(
    cli_explicit: Option<GovernanceFailOn>,
    policy_min: Option<GovernanceFailOn>,
) -> Result<GovernanceFailOn, ApplicationError> {
    match (cli_explicit, policy_min) {
        (Some(cli_val), Some(pol_val)) => {
            if !cli_val.is_at_least_as_strict_as(pol_val) {
                return Err(ApplicationError::InvalidInput {
                    code: "POLICY_FAIL_ON_DOWNGRADE",
                    message: format!(
                        "CLI --fail-on '{}' cannot relax workspace policy governance.fail_on '{}'",
                        cli_val.as_str(),
                        pol_val.as_str()
                    ),
                });
            }
            Ok(cli_val)
        }
        (Some(cli_val), None) => Ok(cli_val),
        (None, Some(pol_val)) => Ok(pol_val),
        (None, None) => Ok(GovernanceFailOn::None),
    }
}

/// Builds a canonical `WorkspacePolicySpec` for `preset`.
pub fn build_policy_preset_spec(preset: WorkspacePolicyPreset) -> WorkspacePolicySpec {
    match preset {
        WorkspacePolicyPreset::StrictReadonly => WorkspacePolicySpec {
            schema_version: WORKSPACE_POLICY_SCHEMA_VERSION,
            mcp: McpWorkspacePolicy {
                enforce_read_only: true,
                allowed_toolsets: Some(vec![
                    "core".to_string(),
                    "workbench".to_string(),
                    "eca".to_string(),
                    "lifecycle".to_string(),
                ]),
                allowed_profiles: Some(vec!["reviewer".to_string()]),
                denied_tools: Vec::new(),
                allowed_export_globs: Some(Vec::new()),
            },
            governance: GovernanceWorkspacePolicy {
                default_waivers_file: None,
                monthly_budget_usd: None,
                fail_on: Some(GovernanceFailOn::High),
                fail_on_expired_waivers: true,
            },
            cli: CliWorkspacePolicy {
                default_profile: Some("reviewer".to_string()),
                use_workspace_policy_by_default: false,
            },
        },
        WorkspacePolicyPreset::CiBalanced => WorkspacePolicySpec {
            schema_version: WORKSPACE_POLICY_SCHEMA_VERSION,
            mcp: McpWorkspacePolicy {
                enforce_read_only: false,
                allowed_toolsets: Some(
                    KNOWN_MCP_TOOLSETS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                ),
                allowed_profiles: None,
                denied_tools: Vec::new(),
                allowed_export_globs: Some(vec!["docs/diagrams/**".to_string()]),
            },
            governance: GovernanceWorkspacePolicy {
                default_waivers_file: None,
                monthly_budget_usd: None,
                fail_on: Some(GovernanceFailOn::High),
                fail_on_expired_waivers: true,
            },
            cli: CliWorkspacePolicy {
                default_profile: Some("architect".to_string()),
                use_workspace_policy_by_default: false,
            },
        },
    }
}

/// Renders a deterministic `.prompt2aws/mcp-policy.yaml` document for `preset`.
pub fn render_policy_preset_yaml(
    preset: WorkspacePolicyPreset,
) -> Result<String, ApplicationError> {
    let spec = build_policy_preset_spec(preset);
    spec.validate()?;
    let opts = serde_saphyr::ser_options! {
        yaml_12: true,
        no_lang_directive: true,
    };
    let body = serde_saphyr::to_string_with_options(&spec, opts).map_err(|err| {
        ApplicationError::InvalidInput {
            code: "POLICY_SERIALIZE_ERROR",
            message: format!("failed serializing workspace policy preset: {err}"),
        }
    })?;
    Ok(format!(
        "# Local workspace policy for prompt2aws (.prompt2aws/ is gitignored; local-only).\n\
         # Note: governance.monthly_budget_usd (if set) is advisory-only and not enforced.\n\
         {body}"
    ))
}

//! Built-in `.prompt2aws/mcp-policy.yaml` preset specs and YAML renderers (`CM-3`, `S2-4`).

use super::catalog::ToolCatalogView;
use super::{
    CliWorkspacePolicy, GovernanceFailOn, GovernanceWorkspacePolicy, McpWorkspacePolicy,
    WorkspacePolicyPreset, WorkspacePolicySpec, WORKSPACE_POLICY_SCHEMA_VERSION,
};
use crate::ApplicationError;

/// Builds a canonical [`WorkspacePolicySpec`] for `preset` against an injected [`ToolCatalogView`].
pub fn build_policy_preset_spec(
    preset: WorkspacePolicyPreset,
    catalog: &ToolCatalogView,
) -> WorkspacePolicySpec {
    match preset {
        WorkspacePolicyPreset::StrictReadonly => {
            let toolsets: Vec<String> = catalog
                .known_toolsets
                .iter()
                .filter(|ts| ts.as_str() != "ai")
                .cloned()
                .collect();
            let reviewer = catalog
                .is_known_profile("reviewer")
                .then(|| "reviewer".to_string());
            WorkspacePolicySpec {
                schema_version: WORKSPACE_POLICY_SCHEMA_VERSION,
                mcp: McpWorkspacePolicy {
                    enforce_read_only: true,
                    allowed_toolsets: Some(toolsets),
                    allowed_profiles: reviewer.clone().map(|p| vec![p]),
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
                    default_profile: reviewer,
                    use_workspace_policy_by_default: false,
                },
            }
        }
        WorkspacePolicyPreset::CiBalanced => {
            let toolsets: Vec<String> = catalog.known_toolsets.iter().cloned().collect();
            let architect = catalog
                .is_known_profile("architect")
                .then(|| "architect".to_string());
            WorkspacePolicySpec {
                schema_version: WORKSPACE_POLICY_SCHEMA_VERSION,
                mcp: McpWorkspacePolicy {
                    enforce_read_only: false,
                    allowed_toolsets: Some(toolsets),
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
                    default_profile: architect,
                    use_workspace_policy_by_default: false,
                },
            }
        }
    }
}

/// Renders a deterministic `.prompt2aws/mcp-policy.yaml` document for `preset` validated
/// against `catalog`.
pub fn render_policy_preset_yaml(
    preset: WorkspacePolicyPreset,
    catalog: &ToolCatalogView,
) -> Result<String, ApplicationError> {
    let spec = build_policy_preset_spec(preset, catalog);
    spec.validate_with_catalog(Some(catalog))?;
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

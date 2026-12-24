//! Shared `.prompt2aws/mcp-policy.yaml` budget snapshot & mid-run tamper guard (`C-P1-5`, `S2-7`).
//!
//! Delegates file reading, YAML parsing, SHA-256 hashing, and fail-closed sticky snapshot
//! tracking to `p2a_application::WorkspacePolicyService` via [`CliReadAccess::read_services`].

use p2a_application::{
    resolve_effective_monthly_budget_usd, BudgetEstimateEvaluation, McpPolicyRequest,
    StickyPolicySnapshot, StickyPolicyStatus, WorkspacePolicySpec,
};

use crate::commands::CliFailure;
use crate::composition_builders::CliReadAccess;

#[derive(Debug)]
pub struct LoadedWorkspacePolicy {
    pub spec: Option<WorkspacePolicySpec>,
    pub snapshot: StickyPolicySnapshot,
}

/// Loads `.prompt2aws/mcp-policy.yaml` through `WorkspacePolicyService` and captures a sticky
/// SHA-256 snapshot for post-evaluation tamper verification.
pub fn load_workspace_policy_with_snapshot(
    runtime: &dyn CliReadAccess,
) -> Result<LoadedWorkspacePolicy, CliFailure> {
    let catalog = prompt2aws_mcp::shared_policy_tool_catalog();
    let req = McpPolicyRequest::unrestricted_for(catalog);
    let snapshot = runtime
        .read_services()
        .refresh_sticky_policy(&req, None, None)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if snapshot.failed_closed {
        let code = snapshot.failure_code.unwrap_or("INVALID_POLICY_FORMAT");
        let reason = snapshot
            .failure_reason
            .clone()
            .unwrap_or_else(|| "failed loading workspace policy".to_string());
        return Err(CliFailure::runtime(format!("{code}: {reason}")).with_error_code(code));
    }
    if let Some(ref spec) = snapshot.policy_spec {
        spec.validate_with_catalog(Some(catalog))
            .map_err(|err| CliFailure::from_application_error(&err))?;
    }
    Ok(LoadedWorkspacePolicy {
        spec: snapshot.policy_spec.clone(),
        snapshot,
    })
}

/// Resolves effective advisory `monthly_budget_usd` and captures the sticky policy snapshot.
pub fn resolve_price_budget_policy(
    runtime: &dyn CliReadAccess,
    cli_budget_usd: Option<f64>,
) -> Result<(Option<f64>, StickyPolicySnapshot), CliFailure> {
    let loaded = load_workspace_policy_with_snapshot(runtime)?;
    let policy_budget = loaded
        .spec
        .as_ref()
        .and_then(|s| s.governance.monthly_budget_usd);
    let effective = resolve_effective_monthly_budget_usd(policy_budget, cli_budget_usd)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    Ok((effective, loaded.snapshot))
}

/// Re-verifies `.prompt2aws/mcp-policy.yaml` after evaluation via `WorkspacePolicyService`,
/// failing closed on deletion, symlink replacement, tampering, or malformed writes (`C-P1-5`).
pub fn verify_policy_snapshot_unchanged(
    runtime: &dyn CliReadAccess,
    previous: &StickyPolicySnapshot,
) -> Result<(), CliFailure> {
    let catalog = prompt2aws_mcp::shared_policy_tool_catalog();
    let req = McpPolicyRequest::unrestricted_for(catalog);
    let current = runtime
        .read_services()
        .refresh_sticky_policy(&req, None, Some(previous))
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let unchanged = match (previous.ever_loaded_policy, current.status) {
        (false, StickyPolicyStatus::Absent | StickyPolicyStatus::Unchanged) => true,
        (true, StickyPolicyStatus::Unchanged) => !current.failed_closed,
        _ => false,
    };
    if unchanged {
        Ok(())
    } else {
        Err(CliFailure::runtime(
            "POLICY_FILE_MODIFIED_DURING_RUN: '.prompt2aws/mcp-policy.yaml' changed during execution; failing closed",
        )
        .with_error_code("POLICY_FILE_MODIFIED_DURING_RUN")
        .with_hint("Re-run the command after workspace policy edits stabilize."))
    }
}

pub(crate) fn attach_budget_evaluation_json(
    mut val: serde_json::Value,
    eval: &BudgetEstimateEvaluation,
) -> Result<String, CliFailure> {
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "effective_monthly_budget_usd".to_string(),
            serde_json::json!(eval.effective_monthly_budget_usd),
        );
        obj.insert(
            "estimate_status".to_string(),
            serde_json::json!(eval.estimate_status),
        );
        obj.insert(
            "monthly_budget_estimate_enforced".to_string(),
            serde_json::json!(eval.monthly_budget_estimate_enforced),
        );
        obj.insert(
            "monthly_budget_enforced".to_string(),
            serde_json::json!(eval.monthly_budget_enforced),
        );
        obj.insert(
            "monthly_budget_advisory_mode".to_string(),
            serde_json::json!(eval.monthly_budget_advisory_mode),
        );
        obj.insert(
            "budget_evaluation".to_string(),
            serde_json::to_value(eval).map_err(|err| CliFailure::runtime(err.to_string()))?,
        );
    }
    serde_json::to_string_pretty(&val).map_err(|err| CliFailure::runtime(err.to_string()))
}

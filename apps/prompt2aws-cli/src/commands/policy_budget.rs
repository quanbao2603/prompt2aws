//! Workspace `.prompt2aws/mcp-policy.yaml` budget resolution & snapshot tamper checks (`C-P1-5`).

use sha2::{Digest, Sha256};

use p2a_application::{
    resolve_effective_monthly_budget_usd, WorkspacePolicySpec, MAX_WORKSPACE_POLICY_BYTES,
    WORKSPACE_POLICY_REL_PATH,
};

use crate::commands::CliFailure;
use crate::composition::CliRuntime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyFileSnapshot {
    pub len: usize,
    pub sha256: [u8; 32],
}

impl PolicyFileSnapshot {
    pub fn from_raw(raw: &str) -> Self {
        let digest = Sha256::digest(raw.as_bytes());
        let mut sha256 = [0u8; 32];
        sha256.copy_from_slice(&digest);
        Self {
            len: raw.len(),
            sha256,
        }
    }
}

#[derive(Debug)]
pub struct LoadedWorkspacePolicy {
    pub spec: Option<WorkspacePolicySpec>,
    pub snapshot: Option<PolicyFileSnapshot>,
}

/// Loads `.prompt2aws/mcp-policy.yaml` with bounded no-symlink I/O and captures a SHA-256 snapshot.
pub fn load_workspace_policy_with_snapshot(
    runtime: &CliRuntime,
) -> Result<LoadedWorkspacePolicy, CliFailure> {
    let raw_opt = runtime.read_workspace_rel_bounded(
        WORKSPACE_POLICY_REL_PATH,
        MAX_WORKSPACE_POLICY_BYTES,
        "workspace policy",
    )?;
    match raw_opt {
        Some(raw) => {
            let snapshot = PolicyFileSnapshot::from_raw(&raw);
            let spec = WorkspacePolicySpec::parse_yaml(&raw)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            Ok(LoadedWorkspacePolicy {
                spec: Some(spec),
                snapshot: Some(snapshot),
            })
        }
        None => Ok(LoadedWorkspacePolicy {
            spec: None,
            snapshot: None,
        }),
    }
}

/// Resolves the effective monthly budget ceiling (`min(policy, cli)`) for `prompt2aws price` (`C-P1-5`).
pub fn resolve_price_budget_policy(
    runtime: &CliRuntime,
    cli_budget_usd: Option<f64>,
) -> Result<(Option<f64>, Option<PolicyFileSnapshot>), CliFailure> {
    let loaded = load_workspace_policy_with_snapshot(runtime)?;
    let policy_budget = loaded
        .spec
        .as_ref()
        .and_then(|s| s.governance.monthly_budget_usd);
    let effective = resolve_effective_monthly_budget_usd(policy_budget, cli_budget_usd)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    Ok((effective, loaded.snapshot))
}

/// Re-verifies `.prompt2aws/mcp-policy.yaml` after evaluation, failing closed on deletion,
/// symlink replacement, tampering, or malformed writes during the run (`C-P1-5`).
pub fn verify_policy_snapshot_unchanged(
    runtime: &CliRuntime,
    expected: Option<&PolicyFileSnapshot>,
) -> Result<(), CliFailure> {
    let current = runtime.read_workspace_rel_bounded(
        WORKSPACE_POLICY_REL_PATH,
        MAX_WORKSPACE_POLICY_BYTES,
        "workspace policy",
    )?;
    match (expected, current) {
        (None, None) => Ok(()),
        (Some(prev), Some(raw)) => {
            let now = PolicyFileSnapshot::from_raw(&raw);
            if &now == prev {
                Ok(())
            } else {
                Err(CliFailure::runtime(
                    "POLICY_FILE_MODIFIED_DURING_RUN: '.prompt2aws/mcp-policy.yaml' changed during execution; failing closed",
                )
                .with_error_code("POLICY_FILE_MODIFIED_DURING_RUN")
                .with_hint("Re-run the command after workspace policy edits stabilize."))
            }
        }
        (Some(_), None) => Err(CliFailure::runtime(
            "POLICY_FILE_MODIFIED_DURING_RUN: '.prompt2aws/mcp-policy.yaml' was removed during execution; failing closed",
        )
        .with_error_code("POLICY_FILE_MODIFIED_DURING_RUN")
        .with_hint("Restore '.prompt2aws/mcp-policy.yaml' and re-run.")),
        (None, Some(_)) => Err(CliFailure::runtime(
            "POLICY_FILE_MODIFIED_DURING_RUN: '.prompt2aws/mcp-policy.yaml' appeared during execution; failing closed",
        )
        .with_error_code("POLICY_FILE_MODIFIED_DURING_RUN")
        .with_hint("Re-run so the newly added workspace policy is applied consistently.")),
    }
}

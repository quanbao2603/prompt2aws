//! Shared workspace-local `.prompt2aws/mcp-policy.yaml` evaluation, waiver verification,
//! and governance precedence helpers (`C3-2`, `M3-2`).

use std::path::{Path, PathBuf};

use p2a_application::{
    enforce_governance_fail_on, intersect_mcp_policy, parse_trusted_waivers_str, redact_chat_text,
    resolve_effective_monthly_budget_usd, GovernanceFailOn, McpPolicyRequest, PolicyWaiver,
    WorkspacePolicySpec, MAX_WAIVERS_FILE_BYTES, MAX_WORKSPACE_POLICY_BYTES,
    MONTHLY_BUDGET_ADVISORY_MODE, MONTHLY_BUDGET_ENFORCED, WORKSPACE_POLICY_REL_PATH,
};

use crate::commands::eca_batch::FailOnThreshold;
use crate::commands::policy_budget::{load_workspace_policy_with_snapshot, PolicyFileSnapshot};
use crate::commands::waivers::load_waivers_file;
use crate::commands::CliFailure;
use crate::composition::CliRuntime;

#[derive(Debug)]
pub struct PolicyInspectionOutcome {
    pub policy_path: PathBuf,
    pub configured: bool,
    pub policy_valid: bool,
    pub spec: Option<WorkspacePolicySpec>,
    pub effective_tools_count: Option<usize>,
    pub waivers_file_status: &'static str,
    pub waivers_count: usize,
    pub expired_waivers_count: usize,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

impl PolicyInspectionOutcome {
    pub fn check_passed(&self, require_configured: bool) -> bool {
        if !self.configured {
            return !require_configured && self.error_code.is_none();
        }
        if !self.policy_valid {
            return false;
        }
        if matches!(self.waivers_file_status, "missing" | "invalid") {
            return false;
        }
        if self.expired_waivers_count > 0
            && self
                .spec
                .as_ref()
                .is_some_and(|s| s.governance.fail_on_expired_waivers)
        {
            return false;
        }
        true
    }
}

fn validate_waivers_extension(rel_path: &str) -> Result<(), CliFailure> {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "yaml" | "yml" | "json") {
        return Err(CliFailure::validation(format!(
            "unsupported waivers file extension '.{ext}' for '{rel_path}'; expected .yaml, .yml, or .json"
        ))
        .with_error_code("INVALID_WAIVER_FORMAT"));
    }
    Ok(())
}

fn load_workspace_waivers_bounded(
    runtime: &CliRuntime,
    rel_path: &str,
) -> Result<Vec<PolicyWaiver>, CliFailure> {
    validate_waivers_extension(rel_path)?;
    let Some(raw) = runtime.read_workspace_rel_bounded(
        rel_path,
        MAX_WAIVERS_FILE_BYTES,
        "workspace policy waivers file",
    )?
    else {
        return Err(CliFailure::runtime(format!(
            "POLICY_WAIVERS_FILE_MISSING: workspace policy default_waivers_file '{rel_path}' not found"
        ))
        .with_error_code("POLICY_WAIVERS_FILE_MISSING"));
    };
    parse_trusted_waivers_str(&raw).map_err(|err| CliFailure::from_application_error(&err))
}

/// Inspects `.prompt2aws/mcp-policy.yaml` and optional `governance.default_waivers_file`
/// without creating or mutating any files on disk.
pub fn inspect_policy_and_waivers(
    runtime: &CliRuntime,
    now_epoch_secs: u64,
) -> PolicyInspectionOutcome {
    let policy_path = runtime.workspace_dir().join(WORKSPACE_POLICY_REL_PATH);
    let raw = match runtime.read_workspace_rel_bounded(
        WORKSPACE_POLICY_REL_PATH,
        MAX_WORKSPACE_POLICY_BYTES,
        "workspace policy",
    ) {
        Ok(Some(text)) => text,
        Ok(None) => {
            return PolicyInspectionOutcome {
                policy_path,
                configured: false,
                policy_valid: true,
                spec: None,
                effective_tools_count: None,
                waivers_file_status: "not_configured",
                waivers_count: 0,
                expired_waivers_count: 0,
                error_code: None,
                error_message: None,
            };
        }
        Err(err) => {
            return PolicyInspectionOutcome {
                policy_path,
                configured: true,
                policy_valid: false,
                spec: None,
                effective_tools_count: None,
                waivers_file_status: "not_checked",
                waivers_count: 0,
                expired_waivers_count: 0,
                error_code: Some(err.error_code),
                error_message: Some(redact_chat_text(&err.message)),
            };
        }
    };

    let spec = match WorkspacePolicySpec::parse_yaml(&raw) {
        Ok(s) => s,
        Err(err) => {
            return PolicyInspectionOutcome {
                policy_path,
                configured: true,
                policy_valid: false,
                spec: None,
                effective_tools_count: None,
                waivers_file_status: "not_checked",
                waivers_count: 0,
                expired_waivers_count: 0,
                error_code: Some(err.error_code().to_string()),
                error_message: Some(redact_chat_text(&err.to_string())),
            };
        }
    };

    let eff = match intersect_mcp_policy(&McpPolicyRequest::default_unrestricted(), Some(&spec)) {
        Ok(eff) => eff,
        Err(err) => {
            return PolicyInspectionOutcome {
                policy_path,
                configured: true,
                policy_valid: false,
                spec: Some(spec),
                effective_tools_count: None,
                waivers_file_status: "not_checked",
                waivers_count: 0,
                expired_waivers_count: 0,
                error_code: Some(err.error_code().to_string()),
                error_message: Some(redact_chat_text(&err.to_string())),
            };
        }
    };

    if let Some(ref default_prof) = spec.cli.default_profile {
        let prof_req = McpPolicyRequest {
            profile: default_prof.clone(),
            ..McpPolicyRequest::default_unrestricted()
        };
        if let Err(err) = intersect_mcp_policy(&prof_req, Some(&spec)) {
            return PolicyInspectionOutcome {
                policy_path,
                configured: true,
                policy_valid: false,
                spec: Some(spec),
                effective_tools_count: None,
                waivers_file_status: "not_checked",
                waivers_count: 0,
                expired_waivers_count: 0,
                error_code: Some(err.error_code().to_string()),
                error_message: Some(redact_chat_text(&err.to_string())),
            };
        }
    }

    let mut waivers_file_status = "not_configured";
    let mut waivers_count = 0usize;
    let mut expired_waivers_count = 0usize;
    let mut error_code = None;
    let mut error_message = None;

    if let Some(ref rel_waivers) = spec.governance.default_waivers_file {
        match load_workspace_waivers_bounded(runtime, rel_waivers) {
            Ok(waivers) => {
                waivers_count = waivers.len();
                expired_waivers_count = waivers
                    .iter()
                    .filter(|w| w.expires_at_epoch_secs <= now_epoch_secs)
                    .count();
                waivers_file_status = "valid";
                if expired_waivers_count > 0 && spec.governance.fail_on_expired_waivers {
                    error_code = Some("EXPIRED_WAIVERS".to_string());
                    error_message = Some(format!(
                        "{expired_waivers_count} policy waiver(s) in '{rel_waivers}' have expired"
                    ));
                }
            }
            Err(err) => {
                waivers_file_status = if err.error_code == "POLICY_WAIVERS_FILE_MISSING" {
                    "missing"
                } else {
                    "invalid"
                };
                error_code = Some(err.error_code);
                error_message = Some(redact_chat_text(&err.message));
            }
        }
    }

    PolicyInspectionOutcome {
        policy_path,
        configured: true,
        policy_valid: true,
        effective_tools_count: Some(eff.effective_tools.len()),
        spec: Some(spec),
        waivers_file_status,
        waivers_count,
        expired_waivers_count,
        error_code,
        error_message,
    }
}

#[derive(Debug)]
pub struct ResolvedGovernancePolicy {
    pub fail_on: FailOnThreshold,
    pub strict_engine: bool,
    pub fail_on_expired_waivers: bool,
    pub waivers: Vec<PolicyWaiver>,
    pub advisory_budget_note: Option<&'static str>,
    pub policy_budget_usd: Option<f64>,
    pub policy_snapshot: Option<PolicyFileSnapshot>,
}

/// Resolves effective governance settings for `review` and `guardrails`, failing closed on
/// malformed policy, missing policy when `--use-workspace-policy` is set, `--fail-on` downgrade,
/// invalid `--budget`, or `--waivers` overriding `governance.default_waivers_file`.
#[allow(clippy::too_many_arguments)]
pub fn resolve_governance_policy(
    runtime: &CliRuntime,
    use_workspace_policy: bool,
    cli_fail_on: Option<FailOnThreshold>,
    is_guardrails: bool,
    guardrails_strict: bool,
    cli_fail_on_expired_waivers: bool,
    cli_waivers_path: Option<&Path>,
    cli_budget_usd: Option<f64>,
) -> Result<ResolvedGovernancePolicy, CliFailure> {
    let loaded = load_workspace_policy_with_snapshot(runtime)?;
    let parsed_spec = loaded.spec;
    let policy_snapshot = loaded.snapshot;
    if parsed_spec.is_none() && use_workspace_policy {
        return Err(CliFailure::runtime(
            "WORKSPACE_POLICY_MISSING: --use-workspace-policy requested, but '.prompt2aws/mcp-policy.yaml' does not exist",
        )
        .with_error_code("WORKSPACE_POLICY_MISSING"));
    }
    let policy_budget_usd = parsed_spec
        .as_ref()
        .and_then(|s| s.governance.monthly_budget_usd);
    let _ = resolve_effective_monthly_budget_usd(policy_budget_usd, cli_budget_usd)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let advisory_budget_note = parsed_spec
        .as_ref()
        .and_then(WorkspacePolicySpec::monthly_budget_advisory_note);

    let active_spec = if use_workspace_policy {
        parsed_spec.as_ref()
    } else {
        parsed_spec
            .as_ref()
            .filter(|spec| spec.cli.use_workspace_policy_by_default)
    };

    let Some(spec) = active_spec else {
        let fail_on = cli_fail_on.unwrap_or(if is_guardrails {
            if guardrails_strict {
                FailOnThreshold::High
            } else {
                FailOnThreshold::Critical
            }
        } else {
            FailOnThreshold::None
        });
        let strict_engine = is_guardrails
            && (guardrails_strict
                || matches!(
                    fail_on,
                    FailOnThreshold::High | FailOnThreshold::Medium | FailOnThreshold::Low
                ));
        let waivers = match cli_waivers_path {
            Some(p) => load_waivers_file(p)?,
            None => Vec::new(),
        };
        return Ok(ResolvedGovernancePolicy {
            fail_on,
            strict_engine,
            fail_on_expired_waivers: cli_fail_on_expired_waivers,
            waivers,
            advisory_budget_note,
            policy_budget_usd,
            policy_snapshot,
        });
    };

    let enforced = enforce_governance_fail_on(
        cli_fail_on.map(FailOnThreshold::to_governance),
        spec.governance.fail_on,
    )
    .map_err(|err| CliFailure::from_application_error(&err))?;

    let fail_on = if is_guardrails && cli_fail_on.is_none() {
        let baseline = if guardrails_strict {
            GovernanceFailOn::High
        } else {
            GovernanceFailOn::Critical
        };
        FailOnThreshold::from_governance(GovernanceFailOn::strictest(baseline, enforced))
    } else {
        FailOnThreshold::from_governance(enforced)
    };

    let strict_engine = is_guardrails
        && (guardrails_strict
            || matches!(
                fail_on,
                FailOnThreshold::High | FailOnThreshold::Medium | FailOnThreshold::Low
            ));
    let fail_on_expired_waivers =
        cli_fail_on_expired_waivers || spec.governance.fail_on_expired_waivers;

    let waivers = match spec.governance.default_waivers_file.as_deref() {
        Some(rel_waivers) => {
            if cli_waivers_path.is_some() {
                return Err(CliFailure::runtime(
                    "POLICY_WAIVERS_OVERRIDE_FORBIDDEN: --waivers cannot override workspace policy governance.default_waivers_file when workspace policy is active",
                )
                .with_error_code("POLICY_WAIVERS_OVERRIDE_FORBIDDEN"));
            }
            load_workspace_waivers_bounded(runtime, rel_waivers)?
        }
        None => match cli_waivers_path {
            Some(p) => load_waivers_file(p)?,
            None => Vec::new(),
        },
    };

    Ok(ResolvedGovernancePolicy {
        fail_on,
        strict_engine,
        fail_on_expired_waivers,
        waivers,
        advisory_budget_note,
        policy_budget_usd,
        policy_snapshot,
    })
}

/// Builds the `checks.mcp_policy` JSON view for `doctor --json`.
pub fn build_doctor_policy_json(outcome: &PolicyInspectionOutcome) -> serde_json::Value {
    let status = if !outcome.configured {
        "pass"
    } else if !outcome.policy_valid || outcome.waivers_file_status == "invalid" {
        "warn"
    } else {
        "pass"
    };
    let spec = outcome.spec.as_ref();
    serde_json::json!({
        "status": status,
        "configured": outcome.configured,
        "valid": outcome.policy_valid,
        "path": outcome.policy_path,
        "local_only": true,
        "default_waivers_file": spec.and_then(|s| s.governance.default_waivers_file.clone()),
        "waivers_file_status": outcome.waivers_file_status,
        "waivers_count": outcome.waivers_count,
        "expired_waivers_count": outcome.expired_waivers_count,
        "enforce_read_only": spec.map(|s| s.mcp.enforce_read_only),
        "fail_on": spec.and_then(|s| s.governance.fail_on.map(|f| f.as_str())),
        "fail_on_expired_waivers": spec.map(|s| s.governance.fail_on_expired_waivers),
        "monthly_budget_usd": spec.and_then(|s| s.governance.monthly_budget_usd),
        "monthly_budget_advisory_mode": MONTHLY_BUDGET_ADVISORY_MODE,
        "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED,
        "monthly_budget_advisory_note": spec.and_then(WorkspacePolicySpec::monthly_budget_advisory_note),
        "error": outcome.error_message,
    })
}

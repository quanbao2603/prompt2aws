//! Workspace-local `.prompt2aws/mcp-policy.yaml` management (`policy init|show|check`) (`C3-2`).
//!
//! `.prompt2aws/` is gitignored; this policy is strictly workspace-local (never a tracked
//! repository/team/CI policy), and `governance.monthly_budget_usd` is strictly advisory-only.

use clap::{Args, Subcommand, ValueEnum};
use p2a_application::{
    render_policy_preset_yaml, WorkspacePolicyPreset, WorkspacePolicySpec,
    MAX_WORKSPACE_POLICY_BYTES, MONTHLY_BUDGET_ADVISORY_MODE, MONTHLY_BUDGET_ENFORCED,
    WORKSPACE_POLICY_REL_PATH, WORKSPACE_POLICY_SCHEMA_VERSION,
};

use crate::commands::review::inspect_policy_and_waivers;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum PolicyPresetArg {
    #[default]
    #[value(name = "strict-readonly")]
    StrictReadonly,
    #[value(name = "ci-balanced")]
    CiBalanced,
}

impl From<PolicyPresetArg> for WorkspacePolicyPreset {
    fn from(value: PolicyPresetArg) -> Self {
        match value {
            PolicyPresetArg::StrictReadonly => Self::StrictReadonly,
            PolicyPresetArg::CiBalanced => Self::CiBalanced,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum PolicyCommands {
    /// Initialize `.prompt2aws/mcp-policy.yaml` from a validated starter preset.
    Init(PolicyInitArgs),
    /// Display the active workspace-local `.prompt2aws/mcp-policy.yaml` (read-existing).
    Show(PolicyShowArgs),
    /// Strictly validate `.prompt2aws/mcp-policy.yaml` and referenced `default_waivers_file`.
    Check(PolicyCheckArgs),
}

#[derive(Debug, Args)]
pub struct PolicyInitArgs {
    /// Starter preset (`strict-readonly` or `ci-balanced`).
    #[arg(long, value_enum, default_value_t = PolicyPresetArg::StrictReadonly)]
    pub preset: PolicyPresetArg,
    /// Confirm overwriting an existing `.prompt2aws/mcp-policy.yaml` without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Force overwriting an existing `.prompt2aws/mcp-policy.yaml` (alias for `--yes`).
    #[arg(long)]
    pub force: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct PolicyShowArgs {
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct PolicyCheckArgs {
    /// Exit with code 1 when `.prompt2aws/mcp-policy.yaml` is absent.
    #[arg(long)]
    pub require: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

pub fn run_policy(command: PolicyCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match command {
        PolicyCommands::Init(args) => run_policy_init(args, global),
        PolicyCommands::Show(args) => run_policy_show(args, global),
        PolicyCommands::Check(args) => run_policy_check(args, global),
    }
}

fn run_policy_init(args: PolicyInitArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let preset: WorkspacePolicyPreset = args.preset.into();
    let yaml = render_policy_preset_yaml(preset, prompt2aws_mcp::shared_policy_tool_catalog())
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let writer = composition_builders::build_output_writer(global)?;
    let overwrite_ok = args.yes || args.force;
    let written = writer.write_workspace_rel_guarded(
        WORKSPACE_POLICY_REL_PATH,
        yaml.as_bytes(),
        overwrite_ok,
        false,
        "write workspace MCP policy",
    )?;

    if args.json {
        let payload = serde_json::json!({
            "schema_version": WORKSPACE_POLICY_SCHEMA_VERSION,
            "action": "policy_init",
            "preset": preset.as_str(),
            "path": written,
            "local_only": true,
            "gitignored_runtime_dir": ".prompt2aws/",
            "monthly_budget_advisory_mode": MONTHLY_BUDGET_ADVISORY_MODE,
            "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED,
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Initialized workspace-local policy '{}' (preset={}, local-only; .prompt2aws/ is gitignored).",
            written.display(),
            preset.as_str()
        );
        println!(
            "  monthly_budget_advisory_mode: {MONTHLY_BUDGET_ADVISORY_MODE} (monthly_budget_enforced: {MONTHLY_BUDGET_ENFORCED})"
        );
    }
    Ok(())
}

fn run_policy_show(args: PolicyShowArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition_builders::build_read_only_runtime(global)?;
    let policy_path = runtime.workspace_dir().join(WORKSPACE_POLICY_REL_PATH);
    let raw_opt = runtime.read_workspace_rel_bounded(
        WORKSPACE_POLICY_REL_PATH,
        MAX_WORKSPACE_POLICY_BYTES,
        "workspace policy",
    )?;

    let Some(raw) = raw_opt else {
        if args.json {
            let payload = serde_json::json!({
                "schema_version": WORKSPACE_POLICY_SCHEMA_VERSION,
                "configured": false,
                "path": policy_path,
                "local_only": true,
                "gitignored_runtime_dir": ".prompt2aws/",
                "policy": serde_json::Value::Null,
                "monthly_budget_advisory_mode": MONTHLY_BUDGET_ADVISORY_MODE,
                "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED,
            });
            let pretty = serde_json::to_string_pretty(&payload)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{pretty}");
        } else {
            println!(
                "No workspace-local policy found at '{}' (legacy defaults apply).",
                policy_path.display()
            );
            println!(
                "  monthly_budget_advisory_mode: {MONTHLY_BUDGET_ADVISORY_MODE} (monthly_budget_enforced: {MONTHLY_BUDGET_ENFORCED})"
            );
        }
        return Ok(());
    };

    let spec = WorkspacePolicySpec::parse_yaml_with_catalog(
        &raw,
        Some(prompt2aws_mcp::shared_policy_tool_catalog()),
    )
    .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        let payload = serde_json::json!({
            "schema_version": spec.schema_version,
            "configured": true,
            "path": policy_path,
            "local_only": true,
            "gitignored_runtime_dir": ".prompt2aws/",
            "policy": spec,
            "monthly_budget_advisory_mode": MONTHLY_BUDGET_ADVISORY_MODE,
            "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED,
            "monthly_budget_advisory_note": spec.monthly_budget_advisory_note(),
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        print!("{raw}");
        if !raw.ends_with('\n') {
            println!();
        }
        println!(
            "# local_only: true (.prompt2aws/ is gitignored) | monthly_budget_advisory_mode: {MONTHLY_BUDGET_ADVISORY_MODE} | monthly_budget_enforced: {MONTHLY_BUDGET_ENFORCED}"
        );
    }
    Ok(())
}

fn run_policy_check(args: PolicyCheckArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition_builders::build_read_only_runtime(global)?;
    let outcome = inspect_policy_and_waivers(&runtime, unix_now_secs());
    let passed = outcome.check_passed(args.require);

    let (error_code, error_message) = if !outcome.configured && args.require {
        (
            Some("WORKSPACE_POLICY_MISSING".to_string()),
            Some(format!(
                "workspace policy '{}' is missing (--require)",
                outcome.policy_path.display()
            )),
        )
    } else {
        (outcome.error_code.clone(), outcome.error_message.clone())
    };

    let status = if !outcome.configured {
        if args.require {
            "missing"
        } else {
            "not_configured"
        }
    } else if passed {
        "valid"
    } else {
        "invalid"
    };

    let spec = outcome.spec.as_ref();
    if args.json {
        let payload = serde_json::json!({
            "schema_version": WORKSPACE_POLICY_SCHEMA_VERSION,
            "configured": outcome.configured,
            "valid": passed,
            "status": status,
            "path": outcome.policy_path,
            "local_only": true,
            "gitignored_runtime_dir": ".prompt2aws/",
            "effective_tools_count": outcome.effective_tools_count,
            "enforce_read_only": spec.map(|s| s.mcp.enforce_read_only),
            "fail_on": spec.and_then(|s| s.governance.fail_on.map(|f| f.as_str())),
            "fail_on_expired_waivers": spec.map(|s| s.governance.fail_on_expired_waivers),
            "default_waivers_file": spec.and_then(|s| s.governance.default_waivers_file.clone()),
            "waivers_file_status": outcome.waivers_file_status,
            "waivers_count": outcome.waivers_count,
            "expired_waivers_count": outcome.expired_waivers_count,
            "monthly_budget_usd": spec.and_then(|s| s.governance.monthly_budget_usd),
            "monthly_budget_advisory_mode": MONTHLY_BUDGET_ADVISORY_MODE,
            "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED,
            "monthly_budget_advisory_note": spec.and_then(WorkspacePolicySpec::monthly_budget_advisory_note),
            "error_code": error_code,
            "error": error_message,
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else if passed {
        println!(
            "POLICY CHECK OK: status={status} path='{}' (local_only=true; .prompt2aws/ is gitignored)",
            outcome.policy_path.display()
        );
        if let Some(count) = outcome.effective_tools_count {
            println!(
                "  effective_tools={count} waivers_status={} waivers={} expired={}",
                outcome.waivers_file_status, outcome.waivers_count, outcome.expired_waivers_count
            );
        }
        if let Some(budget) = spec.and_then(|s| s.governance.monthly_budget_usd) {
            println!("  monthly_budget_usd={budget:.2}");
        }
        println!(
            "  monthly_budget_advisory_mode: {MONTHLY_BUDGET_ADVISORY_MODE} (offline estimates evaluated via price/review/guardrails; live cloud spend is never enforced) | monthly_budget_enforced: {MONTHLY_BUDGET_ENFORCED}"
        );
        if let Some(note) = spec.and_then(WorkspacePolicySpec::monthly_budget_advisory_note) {
            println!("  note: {note}");
        }
    }

    if !passed {
        let code = error_code.unwrap_or_else(|| "INVALID_WORKSPACE_POLICY".to_string());
        let msg = error_message.unwrap_or_else(|| "workspace policy check failed".to_string());
        return Err(CliFailure::validation(msg).with_error_code(code));
    }
    Ok(())
}

//! `review` (Markdown, JSON, SARIF 2.1.0, PR comment, `--out`, `--fail-on`, `--dir`, `--autofix`, `--waivers`)
//! and `guardrails` CLI subcommands (`CLI-0`, `CLI-5`, `C1-4`, `C2-3`).

use std::path::PathBuf;

use clap::{Args, ValueEnum};

use p2a_application::{render_review_markdown, GovernanceReportService, ReviewDocumentRequest};
use p2a_ports::{is_valid_aws_profile_name, LiveGovernanceScanRequest, LiveGovernanceSource};

fn sanitize_artifact_uri(target: &InputTarget<'_>) -> String {
    match target {
        InputTarget::File(path) => {
            let rel_or_raw = if path.is_relative() {
                path.to_string_lossy().into_owned()
            } else if let Ok(cwd) = std::env::current_dir() {
                let canon_cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
                let canon_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                canon_path
                    .strip_prefix(&canon_cwd)
                    .map(|rel| rel.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let fallback = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("architecture.p2a.yaml");
            GovernanceReportService::sanitize_artifact_uri(&rel_or_raw, fallback)
        }
        InputTarget::Stdin => "stdin://document".to_string(),
        InputTarget::Doc(id) => GovernanceReportService::doc_artifact_uri(id),
    }
}

use crate::commands::eca_autofix::run_autofix_flow;
use crate::commands::eca_batch::{
    bundle_fails_threshold, run_guardrails_dir, run_review_dir, FailOnThreshold,
};
use crate::commands::iac_sim_tables::attach_budget_evaluation_json;
use crate::commands::input::{BatchInputTarget, BatchInputTargetArgs, InputTarget};
use crate::commands::output::load_document_with_global;
use crate::commands::policy_budget::verify_policy_snapshot_unchanged;
use crate::commands::policy_eval::{resolve_governance_policy, ResolveGovernancePolicyRequest};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliReadAccess as _};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ReviewFormat {
    Markdown,
    Json,
    Sarif,
    #[value(name = "pr-comment")]
    PrComment,
}

#[derive(Debug, Args)]
pub struct ReviewArgs {
    #[command(flatten)]
    pub target: BatchInputTargetArgs,
    /// Optional monthly USD budget threshold.
    #[arg(long)]
    pub budget: Option<f64>,
    /// Output format (`markdown`, `json`, `sarif`, or `pr-comment`).
    #[arg(long, value_enum, default_value_t = ReviewFormat::Markdown)]
    pub format: ReviewFormat,
    /// Include NotApplicable rules explicitly for full audit trail.
    #[arg(long)]
    pub include_na: bool,
    /// Preview or apply a deterministic 1-click Auto-Fix for a specific finding ID.
    #[arg(long, value_name = "FINDING_ID")]
    pub autofix: Option<String>,
    /// Apply the `--autofix` patch to the source file or `--doc` workspace document (requires `--yes` or TTY confirm).
    #[arg(long)]
    pub apply: bool,
    /// Expected live document revision for CAS when `--autofix --apply --doc <ID>` is used.
    #[arg(long)]
    pub expected_revision: Option<u64>,
    /// Write rendered report atomically to `--out` before exiting on `--fail-on`.
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,
    /// Confirm overwriting `--out` or applying `--autofix --apply` without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Optional YAML/JSON policy waivers file (<= 512 KiB, non-symlink).
    #[arg(long, value_name = "PATH")]
    pub waivers: Option<PathBuf>,
    /// Exit with code 1 when any loaded waiver has expired.
    #[arg(long)]
    pub fail_on_expired_waivers: bool,
    /// Exit with code 1 when open findings meet or exceed severity threshold (waived findings ignored).
    #[arg(long, value_enum)]
    pub fail_on: Option<FailOnThreshold>,
    /// Enforce workspace-local `.prompt2aws/mcp-policy.yaml` governance ceilings (`fail_on`, waivers, expiry).
    #[arg(long)]
    pub use_workspace_policy: bool,
    /// Read official AWS Security Hub, Config, and Well-Architected Tool evidence after offline review.
    #[arg(long)]
    pub live_aws: bool,
    /// AWS region used by live governance sources.
    #[arg(long, default_value = "us-east-1")]
    pub region: String,
    /// Optional AWS profile name used only for this live scan.
    #[arg(long)]
    pub profile: Option<String>,
    /// Comma-separated live sources: `securityhub`, `config`, `wa_tool`.
    #[arg(long)]
    pub sources: Option<String>,
    /// Well-Architected workload ID for the selected live scan.
    #[arg(long)]
    pub wa_workload: Option<String>,
    /// Well-Architected lens alias for the selected live scan.
    #[arg(long)]
    pub wa_lens: Option<String>,
    /// Maximum normalized live findings.
    #[arg(long, default_value_t = 500)]
    pub max_findings: usize,
}

#[derive(Debug, Args)]
pub struct GuardrailsArgs {
    #[command(flatten)]
    pub target: BatchInputTargetArgs,
    /// Enforce strict blocking on Critical and High open findings (alias for `--fail-on high`).
    #[arg(long)]
    pub strict: bool,
    /// Override severity threshold (`none`, `critical`, `high`, `medium`, `low`; waived findings ignored).
    #[arg(long, value_enum)]
    pub fail_on: Option<FailOnThreshold>,
    /// Optional monthly USD budget threshold.
    #[arg(long)]
    pub budget: Option<f64>,
    /// Optional YAML/JSON policy waivers file (<= 512 KiB, non-symlink).
    #[arg(long, value_name = "PATH")]
    pub waivers: Option<PathBuf>,
    /// Exit with code 1 when any loaded waiver has expired.
    #[arg(long)]
    pub fail_on_expired_waivers: bool,
    /// Write rendered report atomically to `--out` before exiting non-zero.
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,
    /// Confirm overwriting existing `--out` or writing outside workspace.
    #[arg(long)]
    pub yes: bool,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
    /// Enforce workspace-local `.prompt2aws/mcp-policy.yaml` governance ceilings (`fail_on`, waivers, expiry).
    #[arg(long)]
    pub use_workspace_policy: bool,
}

fn parse_live_sources(raw: Option<&str>) -> Result<Vec<LiveGovernanceSource>, CliFailure> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    raw.split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| match value.to_ascii_lowercase().as_str() {
            "securityhub" | "security-hub" => Ok(LiveGovernanceSource::SecurityHub),
            "config" | "aws-config" => Ok(LiveGovernanceSource::AwsConfig),
            "wa_tool" | "wellarchitected" | "well-architected" => {
                Ok(LiveGovernanceSource::WellArchitectedTool)
            }
            _ => Err(CliFailure::runtime(format!(
                "unknown live AWS source '{value}'; expected securityhub, config, or wa_tool"
            ))),
        })
        .collect()
}

fn validate_live_aws_args(args: &ReviewArgs) -> Result<(), CliFailure> {
    if args.region.is_empty()
        || args.region.len() > 64
        || !args
            .region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(CliFailure::runtime("invalid AWS region identifier"));
    }
    if args
        .profile
        .as_deref()
        .is_some_and(|profile| !is_valid_aws_profile_name(profile))
    {
        return Err(CliFailure::runtime("invalid AWS profile name"));
    }
    if args.max_findings == 0 || args.max_findings > 1000 {
        return Err(CliFailure::runtime(
            "--max-findings must be between 1 and 1000",
        ));
    }
    Ok(())
}

fn single_target_label(target: &InputTarget<'_>) -> String {
    match target {
        InputTarget::File(p) => p.to_string_lossy().replace('\\', "/"),
        InputTarget::Stdin => "stdin://document".to_string(),
        InputTarget::Doc(id) => format!("doc://{id}"),
    }
}

pub fn run_review(
    args: ReviewArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.live_aws {
        validate_live_aws_args(&args)?;
        if matches!(args.target.resolve()?, BatchInputTarget::Dir(_)) {
            return Err(CliFailure::runtime(
                "--live-aws is supported only for a single document",
            ));
        }
    }
    let target = args.target.resolve()?;
    let runtime = composition::build_compute_runtime(global)?;
    let resolved_policy = resolve_governance_policy(
        &runtime,
        ResolveGovernancePolicyRequest {
            use_workspace_policy: args.use_workspace_policy,
            cli_fail_on: args.fail_on,
            is_guardrails: false,
            guardrails_strict: false,
            cli_fail_on_expired_waivers: args.fail_on_expired_waivers,
            cli_waivers_path: args.waivers.as_deref(),
            cli_budget_usd: args.budget,
        },
    )?;
    if let Some(note) = resolved_policy.advisory_budget_note {
        if !runtime.is_quiet() {
            eprintln!("INFO: {note}");
        }
    }
    let output_writer = args
        .out
        .as_deref()
        .map(|_| composition::build_output_writer(global))
        .transpose()?;

    match target {
        BatchInputTarget::Dir(dir) => {
            if args.autofix.is_some() || args.apply {
                return Err(CliFailure::runtime("--autofix is not supported with --dir"));
            }
            let approved_out = match (output_writer.as_ref(), args.out.as_deref()) {
                (Some(w), Some(p)) => {
                    Some(w.prepare_output_file(p, args.yes, false, "write batch review report")?)
                }
                _ => None,
            };
            run_review_dir(
                &runtime,
                dir,
                &args,
                &resolved_policy,
                output_writer.as_ref().zip(approved_out.as_deref()),
                global,
            )
        }
        BatchInputTarget::Single(input_target) => {
            if let Some(finding_id) = args.autofix.as_deref() {
                if args.out.is_some() {
                    return Err(CliFailure::runtime(
                        "--out cannot be combined with --autofix",
                    ));
                }
                return run_autofix_flow(&args, finding_id, input_target, global);
            }
            if args.apply {
                return Err(CliFailure::runtime(
                    "--apply requires --autofix <FINDING_ID>",
                ));
            }

            let artifact_uri = sanitize_artifact_uri(&input_target);
            let target_label = single_target_label(&input_target);
            let doc = load_document_with_global(input_target, global)?;
            let approved_out = match (output_writer.as_ref(), args.out.as_deref()) {
                (Some(w), Some(p)) => {
                    Some(w.prepare_output_file(p, args.yes, false, "write review report")?)
                }
                _ => None,
            };
            let review_request = ReviewDocumentRequest {
                doc: &doc,
                policy_budget_usd: resolved_policy.policy_budget_usd,
                request_budget_usd: args.budget,
                waivers: resolved_policy.waivers,
                now_epoch_secs: unix_now_secs(),
                strict_guardrails: false,
                include_not_applicable: args.include_na,
            };
            let read_services = runtime.read_services();
            let (bundle, live_payload) = if args.live_aws {
                let sources = parse_live_sources(args.sources.as_deref())?;
                let live_request = LiveGovernanceScanRequest {
                    region: args.region.clone(),
                    profile: args.profile.clone(),
                    sources,
                    wa_workload_id: args.wa_workload.clone(),
                    wa_lens: args.wa_lens.clone(),
                    max_findings: args.max_findings,
                };
                let (live_bundle, _, _) = crate::commands::progress::run_cancellable_async(
                    tokio_rt,
                    None,
                    |cancel| async move {
                        read_services
                            .review_document_with_live_governance(
                                review_request,
                                live_request,
                                cancel.as_ref(),
                            )
                            .await
                    },
                )?;
                let mut reconciled = live_bundle.offline.clone();
                reconciled.review = live_bundle.reconciled_review.clone();
                reconciled.markdown_report = render_review_markdown(&reconciled.review);
                let live_payload = serde_json::to_value(&live_bundle)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                (reconciled, Some(live_payload))
            } else {
                let bundle = read_services
                    .review_document_with_budget_policy(review_request)
                    .map_err(|err| CliFailure::from_application_error(&err))?;
                (bundle, None)
            };
            verify_policy_snapshot_unchanged(&runtime, &resolved_policy.policy_snapshot)?;

            let threshold_failed =
                bundle_fails_threshold(&runtime, &bundle, resolved_policy.fail_on);
            let expired_failed = resolved_policy.fail_on_expired_waivers
                && bundle.review.summary.expired_waivers_count > 0;
            let passed = !threshold_failed && !expired_failed;
            let reports = runtime.read_services().governance_reports();

            let rendered = match args.format {
                ReviewFormat::Markdown => bundle.markdown_report.clone(),
                ReviewFormat::Json => {
                    let val = if let Some(live) = live_payload.clone() {
                        serde_json::json!({ "bundle": bundle, "live_governance": live })
                    } else {
                        serde_json::to_value(&bundle)
                            .map_err(|err| CliFailure::runtime(err.to_string()))?
                    };
                    attach_budget_evaluation_json(val, &bundle.budget_evaluation)?
                }
                ReviewFormat::Sarif => {
                    let sarif = reports.build_bundle_sarif(
                        &bundle,
                        &artifact_uri,
                        bundle.budget_evaluation.effective_monthly_budget_usd,
                        bundle.budget_evaluation.monthly_budget_enforced,
                    );
                    serde_json::to_string_pretty(&sarif)
                        .map_err(|err| CliFailure::runtime(err.to_string()))?
                }
                ReviewFormat::PrComment => reports.render_single_bundle_pr_comment(
                    &bundle,
                    &target_label,
                    bundle.budget_evaluation.effective_monthly_budget_usd,
                    passed,
                ),
            };

            if let (Some(w), Some(out_path)) = (output_writer.as_ref(), approved_out.as_deref()) {
                w.write_file_atomic(out_path, rendered.as_bytes())?;
            } else if matches!(
                args.format,
                ReviewFormat::Markdown | ReviewFormat::PrComment
            ) {
                print!("{rendered}");
            } else {
                println!("{rendered}");
            }

            if bundle.review.summary.expired_waivers_count > 0 && !runtime.is_quiet() {
                eprintln!(
                    "WARNING: {} policy waiver(s) have expired and reverted to open",
                    bundle.review.summary.expired_waivers_count
                );
            }
            if expired_failed {
                return Err(CliFailure::validation(format!(
                    "{} policy waiver(s) have expired",
                    bundle.review.summary.expired_waivers_count
                )));
            }
            if threshold_failed {
                return Err(CliFailure::validation(format!(
                    "review failed threshold --fail-on {}",
                    resolved_policy.fail_on.as_str()
                )));
            }
            Ok(())
        }
    }
}

pub fn run_guardrails(args: GuardrailsArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let target = args.target.resolve()?;
    let runtime = composition::build_compute_runtime(global)?;
    let resolved_policy = resolve_governance_policy(
        &runtime,
        ResolveGovernancePolicyRequest {
            use_workspace_policy: args.use_workspace_policy,
            cli_fail_on: args.fail_on,
            is_guardrails: true,
            guardrails_strict: args.strict,
            cli_fail_on_expired_waivers: args.fail_on_expired_waivers,
            cli_waivers_path: args.waivers.as_deref(),
            cli_budget_usd: args.budget,
        },
    )?;
    if let Some(note) = resolved_policy.advisory_budget_note {
        if !runtime.is_quiet() {
            eprintln!("INFO: {note}");
        }
    }
    let output_writer = args
        .out
        .as_deref()
        .map(|_| composition::build_output_writer(global))
        .transpose()?;
    let approved_out = match (output_writer.as_ref(), args.out.as_deref()) {
        (Some(w), Some(p)) => {
            Some(w.prepare_output_file(p, args.yes, false, "write guardrails report")?)
        }
        _ => None,
    };

    if let BatchInputTarget::Dir(dir) = target {
        return run_guardrails_dir(
            &runtime,
            dir,
            &args,
            &resolved_policy,
            output_writer.as_ref().zip(approved_out.as_deref()),
        );
    }

    let threshold = resolved_policy.fail_on;
    let strict_engine = resolved_policy.strict_engine;
    let fail_on_expired = resolved_policy.fail_on_expired_waivers;
    let BatchInputTarget::Single(input_target) = target else {
        return Err(CliFailure::runtime("expected single document input target"));
    };
    let doc = load_document_with_global(input_target, global)?;
    let bundle = runtime
        .read_services()
        .review_document_with_budget_policy(ReviewDocumentRequest {
            doc: &doc,
            policy_budget_usd: resolved_policy.policy_budget_usd,
            request_budget_usd: args.budget,
            waivers: resolved_policy.waivers,
            now_epoch_secs: unix_now_secs(),
            strict_guardrails: strict_engine,
            include_not_applicable: false,
        })
        .map_err(|err| CliFailure::from_application_error(&err))?;
    verify_policy_snapshot_unchanged(&runtime, &resolved_policy.policy_snapshot)?;

    let threshold_failed = bundle_fails_threshold(&runtime, &bundle, threshold)
        || (args.fail_on.is_none() && !bundle.review.guardrail_passed);
    let output_text = if args.json {
        let val = serde_json::to_value(&bundle.review)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        attach_budget_evaluation_json(val, &bundle.budget_evaluation)?
    } else {
        let mut s = format!(
            "Guardrails ({}): {} | open={} unknown={} blocking={} | est=${:.2}/mo | budget_evaluation={} estimate_status={} monthly_budget_enforced={}",
            if strict_engine { "strict" } else { "standard" },
            if !threshold_failed { "PASS" } else { "BLOCKED" },
            bundle.review.summary.open_count,
            bundle.review.summary.unknown_count,
            bundle.review.summary.blocking_guardrails,
            bundle.pricing.total_monthly_usd_est,
            bundle.budget_evaluation.budget_evaluation.as_str(),
            bundle.budget_evaluation.estimate_status.as_str(),
            bundle.budget_evaluation.monthly_budget_enforced,
        );
        for f in &bundle.review.findings {
            let affected = if f.affected_ids.is_empty() {
                "-".to_string()
            } else {
                f.affected_ids.join(", ")
            };
            s.push_str(&format!(
                "\n  [{}] ({}/{}) {} -> {}",
                f.rule_id,
                f.severity.as_str(),
                f.status.as_str(),
                f.title,
                affected
            ));
        }
        s
    };

    if let (Some(w), Some(p)) = (output_writer.as_ref(), approved_out.as_deref()) {
        w.write_file_atomic(p, output_text.as_bytes())?;
    } else {
        println!("{output_text}");
    }
    if bundle.review.summary.expired_waivers_count > 0 && !runtime.is_quiet() {
        eprintln!(
            "WARNING: {} policy waiver(s) have expired and reverted to open",
            bundle.review.summary.expired_waivers_count
        );
    }
    if fail_on_expired && bundle.review.summary.expired_waivers_count > 0 {
        return Err(CliFailure::validation(format!(
            "{} policy waiver(s) have expired",
            bundle.review.summary.expired_waivers_count
        )));
    }
    if threshold_failed {
        return Err(CliFailure::validation(
            "architecture guardrails check blocked due to open findings",
        ));
    }
    Ok(())
}

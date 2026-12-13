//! `review` (Markdown, JSON, SARIF 2.1.0, PR comment, `--out`, `--fail-on`, `--dir`, `--autofix`, `--waivers`)
//! and `guardrails` CLI subcommands (`CLI-0`, `CLI-5`, `C1-4`, `C2-3`).

use std::path::PathBuf;

use clap::{Args, ValueEnum};

use crate::commands::eca_autofix::run_autofix_flow;
use crate::commands::eca_batch::{
    bundle_fails_threshold, evaluate_batch_reviews, run_review_dir, FailOnThreshold,
};
use crate::commands::eca_pr_comment::render_pr_comment;
use crate::commands::eca_sarif::{build_sarif_report, sanitize_artifact_uri};
use crate::commands::input::{BatchInputTarget, BatchInputTargetArgs, InputTarget};
use crate::commands::output::load_document_with_global;
use crate::commands::policy_eval::resolve_governance_policy;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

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

fn single_target_label(target: &InputTarget<'_>) -> String {
    match target {
        InputTarget::File(p) => p.to_string_lossy().replace('\\', "/"),
        InputTarget::Stdin => "stdin://document".to_string(),
        InputTarget::Doc(id) => format!("doc://{id}"),
    }
}

pub fn run_review(args: ReviewArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let target = args.target.resolve()?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let resolved_policy = resolve_governance_policy(
        &runtime,
        args.use_workspace_policy,
        args.fail_on,
        false,
        false,
        args.fail_on_expired_waivers,
        args.waivers.as_deref(),
    )?;
    if let Some(note) = resolved_policy.advisory_budget_note {
        if !runtime.is_quiet() {
            eprintln!("INFO: {note}");
        }
    }

    match target {
        BatchInputTarget::Dir(dir) => {
            if args.autofix.is_some() || args.apply {
                return Err(CliFailure::runtime("--autofix is not supported with --dir"));
            }
            let approved_out = match args.out.as_deref() {
                Some(p) => Some(runtime.prepare_output_file(
                    p,
                    args.yes,
                    false,
                    "write batch review report",
                )?),
                None => None,
            };
            run_review_dir(
                &runtime,
                dir,
                &args,
                &resolved_policy,
                approved_out.as_deref(),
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
            let approved_out = match args.out.as_deref() {
                Some(p) => {
                    Some(runtime.prepare_output_file(p, args.yes, false, "write review report")?)
                }
                None => None,
            };
            let bundle = runtime
                .services
                .governance
                .review_document(
                    &doc,
                    args.budget,
                    resolved_policy.waivers,
                    unix_now_secs(),
                    false,
                    args.include_na,
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;

            let threshold_failed = bundle_fails_threshold(&bundle, resolved_policy.fail_on);
            let expired_failed = resolved_policy.fail_on_expired_waivers
                && bundle.review.summary.expired_waivers_count > 0;
            let passed = !threshold_failed && !expired_failed;

            let rendered = match args.format {
                ReviewFormat::Markdown => bundle.markdown_report.clone(),
                ReviewFormat::Json => serde_json::to_string_pretty(&bundle)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?,
                ReviewFormat::Sarif => {
                    let sarif = build_sarif_report(&bundle, &artifact_uri);
                    serde_json::to_string_pretty(&sarif)
                        .map_err(|err| CliFailure::runtime(err.to_string()))?
                }
                ReviewFormat::PrComment => render_pr_comment(
                    &[(target_label.as_str(), Ok(&bundle))],
                    &target_label,
                    args.budget,
                    passed,
                ),
            };

            if let Some(out_path) = approved_out.as_deref() {
                runtime.write_file_atomic(out_path, rendered.as_bytes())?;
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
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let resolved_policy = resolve_governance_policy(
        &runtime,
        args.use_workspace_policy,
        args.fail_on,
        true,
        args.strict,
        args.fail_on_expired_waivers,
        args.waivers.as_deref(),
    )?;
    if let Some(note) = resolved_policy.advisory_budget_note {
        if !runtime.is_quiet() {
            eprintln!("INFO: {note}");
        }
    }
    let threshold = resolved_policy.fail_on;
    let strict_engine = resolved_policy.strict_engine;
    let fail_on_expired = resolved_policy.fail_on_expired_waivers;
    let waivers = resolved_policy.waivers;
    let approved_out = match args.out.as_deref() {
        Some(p) => {
            Some(runtime.prepare_output_file(p, args.yes, false, "write guardrails report")?)
        }
        None => None,
    };

    if let BatchInputTarget::Dir(dir) = target {
        let batch =
            evaluate_batch_reviews(&runtime, dir, args.budget, &waivers, strict_engine, false)?;
        let evaluated = batch.items;
        let read_errors = batch.read_errors;
        let expired_total = batch.expired_total;
        let mut blocked = 0usize;
        let mut files_json = Vec::with_capacity(evaluated.len());
        let mut lines = Vec::new();
        for (path, res) in &evaluated {
            match res {
                Ok(b) => {
                    let fail = bundle_fails_threshold(b, threshold)
                        || (args.fail_on.is_none() && !b.review.guardrail_passed);
                    if fail {
                        blocked += 1;
                    }
                    files_json.push(serde_json::json!({
                        "path": path, "ok": !fail,
                        "est_monthly_usd": b.pricing.total_monthly_usd_est, "review": b.review,
                    }));
                    lines.push(format!(
                        "  {path} -> {} (open={}, blocking={}, est=${:.2}/mo)",
                        if fail { "BLOCKED" } else { "PASS" },
                        b.review.summary.open_count,
                        b.review.summary.blocking_guardrails,
                        b.pricing.total_monthly_usd_est
                    ));
                }
                Err(err) => {
                    blocked += 1;
                    files_json.push(serde_json::json!({ "path": path, "ok": false, "error": err }));
                    lines.push(format!("  {path} -> ERROR: {err}"));
                }
            }
        }
        let passed = read_errors == 0 && blocked == 0 && !(fail_on_expired && expired_total > 0);
        let text = if args.json {
            serde_json::to_string_pretty(&serde_json::json!({
                "mode": "batch_dir", "fail_on": threshold.as_str(),
                "files_scanned": evaluated.len(), "files_failed": blocked,
                "expired_waivers_count": expired_total, "guardrail_passed": passed,
                "files": files_json,
            }))
            .map_err(|e| CliFailure::runtime(e.to_string()))?
        } else {
            format!(
                "Guardrails Batch ({}): {} | files={} failed={} expired_waivers={}\n{}",
                threshold.as_str(),
                if passed { "PASS" } else { "BLOCKED" },
                evaluated.len(),
                blocked,
                expired_total,
                lines.join("\n")
            )
        };
        if let Some(p) = approved_out.as_deref() {
            runtime.write_file_atomic(p, text.as_bytes())?;
        } else {
            println!("{text}");
        }
        if expired_total > 0 && !runtime.is_quiet() {
            eprintln!(
                "WARNING: {expired_total} policy waiver(s) have expired and reverted to open"
            );
        }
        if !passed {
            return Err(CliFailure::validation(
                "architecture guardrails batch check blocked due to open findings, expired waivers, or read errors",
            ));
        }
        return Ok(());
    }

    let BatchInputTarget::Single(input_target) = target else {
        return Err(CliFailure::runtime("expected single document input target"));
    };
    let doc = load_document_with_global(input_target, global)?;
    let bundle = runtime
        .services
        .governance
        .review_document(
            &doc,
            args.budget,
            waivers,
            unix_now_secs(),
            strict_engine,
            false,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let threshold_failed = bundle_fails_threshold(&bundle, threshold)
        || (args.fail_on.is_none() && !bundle.review.guardrail_passed);
    let output_text = if args.json {
        serde_json::to_string_pretty(&bundle.review)
            .map_err(|err| CliFailure::runtime(err.to_string()))?
    } else {
        let mut s = format!(
            "Guardrails ({}): {} | open={} unknown={} blocking={} | est=${:.2}/mo",
            if strict_engine { "strict" } else { "standard" },
            if !threshold_failed { "PASS" } else { "BLOCKED" },
            bundle.review.summary.open_count,
            bundle.review.summary.unknown_count,
            bundle.review.summary.blocking_guardrails,
            bundle.pricing.total_monthly_usd_est
        );
        for f in &bundle.review.findings {
            s.push_str(&format!(
                "\n  [{}] ({}/{}) {} -> {:?}",
                f.rule_id,
                f.severity.as_str(),
                f.status.as_str(),
                f.title,
                f.affected_ids
            ));
        }
        s
    };

    if let Some(p) = approved_out.as_deref() {
        runtime.write_file_atomic(p, output_text.as_bytes())?;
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

//! Single-command CI monorepo pipeline (`prompt2aws ci-check --dir <DIR>`) (`P2-3`).
//!
//! Runs bounded no-symlink validation + 6-pillar Well-Architected review + Guardrails +
//! workspace budget policy evaluation, optional IaC drift comparison (`--iac`), and optional
//! SARIF 2.1.0 (`--sarif-out`) and `< 4 KiB` PR summary Markdown (`--pr-comment-out`) exports
//! in one deterministic invocation.

use std::path::PathBuf;

use clap::Args;
use p2a_application::{
    effective_monthly_budget_usd, parse_guardrail_policy, MONTHLY_BUDGET_ENFORCED,
};

use super::batch::{evaluate_batch_reviews, BatchReviewRequest};
use super::policy_budget::verify_policy_snapshot_unchanged;
use super::policy_eval::{resolve_governance_policy, ResolveGovernancePolicyRequest};
use super::types::{bundle_fails_threshold, FailOnThreshold};
use crate::commands::iac::{read_source_concat_bounded, IacSourceKindArg};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _, CliWorkspaceReadAccess as _};

#[derive(Debug, Args)]
pub struct CiCheckArgs {
    /// Directory containing `.p2a.yaml` / `.p2a.json` architecture files.
    #[arg(long, value_name = "DIR")]
    pub dir: PathBuf,
    /// Optional monthly USD budget threshold (`min` tightened with workspace policy).
    #[arg(long)]
    pub budget: Option<f64>,
    /// Minimum open finding severity that fails CI (`none`, `critical`, `high`, `medium`, `low`).
    #[arg(long, value_enum)]
    pub fail_on: Option<FailOnThreshold>,
    /// Enforce workspace `.prompt2aws/mcp-policy.yaml` rules and defaults.
    #[arg(long)]
    pub use_workspace_policy: bool,
    /// Optional waivers YAML/JSON file path.
    #[arg(long)]
    pub waivers: Option<PathBuf>,
    /// Fail when any matched waiver is expired.
    #[arg(long)]
    pub fail_on_expired_waivers: bool,
    /// Enforce strict guardrail profile (`high` baseline).
    #[arg(long)]
    pub strict: bool,
    /// Optional Terraform file or directory to check drift against.
    #[arg(long, value_name = "PATH")]
    pub iac: Option<PathBuf>,
    /// Optional persisted document ID for `--iac` drift check (defaults to first scanned doc in `--dir`).
    #[arg(long, requires = "iac")]
    pub iac_doc: Option<String>,
    /// Optional path to write SARIF 2.1.0 report.
    #[arg(long, value_name = "FILE")]
    pub sarif_out: Option<PathBuf>,
    /// Optional path to write `< 4 KiB` PR comment Markdown (`<!-- prompt2aws-review-summary -->`).
    #[arg(long, value_name = "FILE")]
    pub pr_comment_out: Option<PathBuf>,
    /// Confirm writing output files without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Emit JSON summary report to stdout.
    #[arg(long)]
    pub json: bool,
}

pub fn run_ci_check(args: CiCheckArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition_builders::build_compute_runtime(global)?;
    let policy = resolve_governance_policy(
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

    let output_writer = (args.sarif_out.is_some() || args.pr_comment_out.is_some())
        .then(|| composition_builders::build_output_writer(global))
        .transpose()?;
    let approved_sarif = match (output_writer.as_ref(), args.sarif_out.as_deref()) {
        (Some(w), Some(p)) => {
            Some(w.prepare_output_file(p, args.yes, false, "write CI SARIF report")?)
        }
        _ => None,
    };
    let approved_pr = match (output_writer.as_ref(), args.pr_comment_out.as_deref()) {
        (Some(w), Some(p)) => {
            Some(w.prepare_output_file(p, args.yes, false, "write CI PR comment Markdown")?)
        }
        _ => None,
    };

    let batch = evaluate_batch_reviews(
        &runtime,
        BatchReviewRequest {
            dir: &args.dir,
            policy_budget_usd: policy.policy_budget_usd,
            budget: args.budget,
            waivers: &policy.waivers,
            strict_engine: policy.strict_engine,
            include_na: false,
        },
    )?;
    verify_policy_snapshot_unchanged(&runtime, &policy.policy_snapshot)?;

    let threshold = policy.fail_on;
    let mut blocked = 0usize;
    let mut total_usd = 0.0_f64;
    let mut file_summaries = Vec::with_capacity(batch.items.len());
    for (rel, res) in &batch.items {
        match res {
            Ok(b) => {
                total_usd += b.pricing.total_monthly_usd_est;
                let fail = bundle_fails_threshold(&runtime, b, threshold)
                    || (args.fail_on.is_none() && !b.review.guardrail_passed);
                if fail {
                    blocked += 1;
                }
                file_summaries.push(serde_json::json!({
                    "path": rel,
                    "ok": !fail,
                    "est_monthly_usd": b.pricing.total_monthly_usd_est,
                    "open_findings": b.review.summary.open_count,
                    "blocking_guardrails": b.review.summary.blocking_guardrails,
                    "budget_evaluation": b.budget_evaluation,
                }));
            }
            Err(err) => {
                blocked += 1;
                file_summaries.push(serde_json::json!({
                    "path": rel,
                    "ok": false,
                    "error": err,
                }));
            }
        }
    }

    let drift_summary = match args.iac.as_deref() {
        Some(iac_path) => {
            let (source_id, content) =
                read_source_concat_bounded(iac_path, IacSourceKindArg::Terraform)?;
            let doc_opt = if let Some(doc_id) = args.iac_doc.as_deref() {
                let ro = composition_builders::build_read_only_runtime(global)?;
                ro.workspace_read_services()
                    .open_document(doc_id)
                    .map_err(|err| CliFailure::from_application_error(&err))?
            } else {
                batch
                    .items
                    .iter()
                    .find_map(|(_, r)| r.as_ref().ok().map(|b| b.review.document_id.clone()))
                    .and_then(|id| {
                        crate::commands::input::scan_p2a_raw_directory(
                            &args.dir,
                            crate::commands::input::MAX_DOC_INPUT_BYTES,
                        )
                        .ok()
                        .and_then(|raws| {
                            raws.into_iter().find_map(|r| {
                                r.bytes.ok().and_then(|b| {
                                    crate::commands::input::parse_document_bytes(
                                        &b,
                                        Some(&r.abs_path),
                                    )
                                    .ok()
                                    .filter(|d| d.meta.id == id)
                                })
                            })
                        })
                    })
            };
            if let Some(doc) = doc_opt {
                let bundle = runtime
                    .read_services()
                    .compare_diagram_against_iac(
                        &doc,
                        "terraform",
                        &source_id,
                        &content,
                        parse_guardrail_policy(None),
                        &format!("epoch:{}", unix_now_secs()),
                    )
                    .map_err(|err| CliFailure::from_application_error(&err))?;
                Some(serde_json::json!({
                    "document_id": doc.meta.id,
                    "source_id": source_id,
                    "drift_items": bundle.drift.items.len(),
                    "stale_candidates": bundle.drift.stale_candidates.len(),
                }))
            } else {
                None
            }
        }
        None => None,
    };

    let expired_failed = policy.fail_on_expired_waivers && batch.expired_total > 0;
    let passed = batch.read_errors == 0 && blocked == 0 && !expired_failed;
    let eff_budget = effective_monthly_budget_usd(policy.policy_budget_usd, args.budget);

    let item_refs: Vec<(
        &str,
        Result<&p2a_application::ArchitectureReviewBundle, &str>,
    )> = batch
        .items
        .iter()
        .map(|(u, r)| (u.as_str(), r.as_ref().map_err(String::as_str)))
        .collect();

    let reports = runtime.read_services().governance_reports();
    if let (Some(w), Some(sarif_path)) = (output_writer.as_ref(), approved_sarif.as_deref()) {
        let sarif = reports.build_batch_bundle_sarif(&item_refs, eff_budget);
        let text =
            serde_json::to_string_pretty(&sarif).map_err(|e| CliFailure::runtime(e.to_string()))?;
        w.write_file_atomic(sarif_path, text.as_bytes())?;
    }
    if let (Some(w), Some(pr_path)) = (output_writer.as_ref(), approved_pr.as_deref()) {
        let md = reports.render_batch_pr_comment(
            &item_refs,
            &args.dir.to_string_lossy(),
            eff_budget,
            passed,
        );
        w.write_file_atomic(pr_path, md.as_bytes())?;
    }

    if args.json {
        let payload = serde_json::json!({
            "passed": passed,
            "fail_on": threshold.as_str(),
            "files_scanned": batch.items.len(),
            "files_failed": blocked,
            "read_errors": batch.read_errors,
            "expired_waivers_count": batch.expired_total,
            "total_est_monthly_usd": total_usd,
            "effective_monthly_budget_usd": eff_budget,
            "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED,
            "drift": drift_summary,
            "files": file_summaries,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|e| CliFailure::runtime(e.to_string()))?
        );
    } else {
        println!(
            "CI Check ({}): {} | files={} failed={} expired_waivers={} est=${total_usd:.2}/mo",
            threshold.as_str(),
            if passed { "PASS" } else { "BLOCKED" },
            batch.items.len(),
            blocked,
            batch.expired_total,
        );
    }

    if !passed {
        return Err(CliFailure::validation(
            "ci-check failed due to validation errors, blocked findings, or expired waivers",
        ));
    }
    Ok(())
}

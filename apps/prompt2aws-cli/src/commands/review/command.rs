//! `review` (Markdown, JSON, SARIF 2.1.0, PR comment, `--out`, `--fail-on`, `--dir`, `--autofix`, `--waivers`)
//! CLI subcommand (`CLI-0`, `CLI-5`, `C1-4`, `C2-3`).

use p2a_application::{render_review_markdown, ReviewDocumentRequest};
use p2a_ports::LiveGovernanceScanRequest;

use super::autofix::run_autofix_flow;
use super::batch::run_review_dir;
use super::format::{render_review_output, sanitize_artifact_uri, single_target_label};
use super::policy_budget::verify_policy_snapshot_unchanged;
use super::policy_eval::{resolve_governance_policy, ResolveGovernancePolicyRequest};
use super::types::{bundle_fails_threshold, ReviewArgs, ReviewFormat};
use crate::commands::input::BatchInputTarget;
use crate::commands::output::load_document_with_global;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

fn build_live_scan_request(args: &ReviewArgs) -> Result<LiveGovernanceScanRequest, CliFailure> {
    let raw_sources: Vec<&str> = args
        .sources
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect();
    let sources = LiveGovernanceScanRequest::parse_sources(raw_sources)
        .map_err(|err| CliFailure::runtime(err.message))?;
    LiveGovernanceScanRequest {
        region: args.region.clone(),
        profile: args.profile.clone(),
        sources,
        wa_workload_id: args.wa_workload.clone(),
        wa_lens: args.wa_lens.clone(),
        max_findings: args.max_findings,
    }
    .validated()
    .map_err(|err| CliFailure::runtime(err.message))
}

pub fn run_review(
    args: ReviewArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let live_request = if args.live_aws {
        let req = build_live_scan_request(&args)?;
        if matches!(args.target.resolve()?, BatchInputTarget::Dir(_)) {
            return Err(CliFailure::runtime(
                "--live-aws is supported only for a single document",
            ));
        }
        Some(req)
    } else {
        None
    };
    let target = args.target.resolve()?;
    let runtime = composition_builders::build_compute_runtime(global)?;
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
        .map(|_| composition_builders::build_output_writer(global))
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
            let (bundle, live_payload) = if let Some(live_request) = live_request {
                let (live_bundle, _, _) = crate::commands::output::run_cancellable_async(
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
            let rendered = render_review_output(
                args.format,
                &bundle,
                live_payload.as_ref(),
                &artifact_uri,
                &target_label,
                &reports,
                passed,
            )?;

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

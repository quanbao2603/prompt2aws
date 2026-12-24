//! `guardrails` CLI subcommand handler (`CLI-0`, `CLI-5`, `C1-4`, `C2-3`).

use p2a_application::ReviewDocumentRequest;

use super::batch::run_guardrails_dir;
use super::policy_budget::{attach_budget_evaluation_json, verify_policy_snapshot_unchanged};
use super::policy_eval::{resolve_governance_policy, ResolveGovernancePolicyRequest};
use super::types::{bundle_fails_threshold, GuardrailsArgs};
use crate::commands::input::BatchInputTarget;
use crate::commands::output::load_document_with_global;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

pub fn run_guardrails(args: GuardrailsArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let target = args.target.resolve()?;
    let runtime = composition_builders::build_compute_runtime(global)?;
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
        .map(|_| composition_builders::build_output_writer(global))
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

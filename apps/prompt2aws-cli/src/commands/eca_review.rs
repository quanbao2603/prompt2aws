//! `review` and `guardrails` CLI subcommands (`ECA-1`..`ECA-3`, `CLI-0`).

use clap::{Args, ValueEnum};

use crate::commands::input::{load_document_from_target, InputTargetArgs};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReviewFormat {
    Markdown,
    Json,
}

#[derive(Debug, Args)]
pub struct ReviewArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Optional monthly USD budget threshold.
    #[arg(long)]
    pub budget: Option<f64>,
    /// Output format (markdown or json).
    #[arg(long, value_enum, default_value_t = ReviewFormat::Markdown)]
    pub format: ReviewFormat,
    /// Include NotApplicable rules explicitly for full audit trail.
    #[arg(long)]
    pub include_na: bool,
}

#[derive(Debug, Args)]
pub struct GuardrailsArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Enforce strict blocking on Critical and High findings.
    #[arg(long)]
    pub strict: bool,
    /// Optional monthly USD budget threshold.
    #[arg(long)]
    pub budget: Option<f64>,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
}

pub fn run_review(args: ReviewArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_from_target(input_target)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let bundle = runtime
        .services
        .governance
        .review_document(
            &doc,
            args.budget,
            Vec::new(),
            unix_now_secs(),
            false,
            args.include_na,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    match args.format {
        ReviewFormat::Markdown => print!("{}", bundle.markdown_report),
        ReviewFormat::Json => {
            let out = serde_json::to_string_pretty(&bundle)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{out}");
        }
    }
    Ok(())
}

pub fn run_guardrails(args: GuardrailsArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_from_target(input_target)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let bundle = runtime
        .services
        .governance
        .review_document(
            &doc,
            args.budget,
            Vec::new(),
            unix_now_secs(),
            args.strict,
            false,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        let out = serde_json::to_string_pretty(&bundle.review)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{out}");
    } else {
        println!(
            "Guardrails ({}): {} | open={} unknown={} blocking={} | est=${:.2}/mo",
            if args.strict { "strict" } else { "standard" },
            if bundle.review.guardrail_passed {
                "PASS"
            } else {
                "BLOCKED"
            },
            bundle.review.summary.open_count,
            bundle.review.summary.unknown_count,
            bundle.review.summary.blocking_guardrails,
            bundle.pricing.total_monthly_usd_est
        );
        for f in &bundle.review.findings {
            println!(
                "  [{}] ({}/{}) {} -> {:?}",
                f.rule_id,
                f.severity.as_str(),
                f.status.as_str(),
                f.title,
                f.affected_ids
            );
        }
    }

    if !bundle.review.guardrail_passed {
        return Err(CliFailure::validation(
            "architecture guardrails check blocked due to open findings",
        ));
    }
    Ok(())
}

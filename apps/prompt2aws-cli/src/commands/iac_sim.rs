//! `terraform`, `price`, and `simulate` CLI subcommands (`CLI-0`, `CLI-5`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::{Args, ValueEnum};
use p2a_application::{
    estimate_offline_for_page, evaluate_budget_against_pricing, ApplicationError,
    ExportArchitectureRequest, IacTargetFormat, PricingEstimateOptions, WorkloadPreset,
};
use p2a_ports::BulkPricingSyncRequest;

use crate::commands::format_utils::format_sim_status;
use crate::commands::iac_sim_tables::{
    attach_budget_evaluation_json, parse_what_if_overrides, print_budget_summary_line,
    print_pricing_bom_table, print_simulation_tables,
};
use crate::commands::input::{load_document_from_path, InputTargetArgs};
use crate::commands::output::load_document_with_global;
use crate::commands::policy_budget::{
    resolve_price_budget_policy, verify_policy_snapshot_unchanged,
};
use crate::commands::progress::run_cancellable_async;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliReadAccess as _};

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum IacOutputFormatArg {
    #[default]
    Terraform,
    Cloudformation,
    Cdk,
}

impl IacOutputFormatArg {
    pub fn to_target_format(self) -> IacTargetFormat {
        match self {
            Self::Terraform => IacTargetFormat::Terraform,
            Self::Cloudformation => IacTargetFormat::CloudFormation,
            Self::Cdk => IacTargetFormat::CdkTypeScript,
        }
    }
}

#[derive(Debug, Args)]
pub struct TerraformArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to project to IaC (defaults to active/first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Enforce strict AWS scope validation before generating IaC.
    #[arg(long)]
    pub strict_aws: bool,
    /// Target output directory for generated IaC files (omit or use --dry-run to preview).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Target IaC output format (`terraform` | `cloudformation` | `cdk`).
    #[arg(long, value_enum, default_value_t = IacOutputFormatArg::Terraform)]
    pub format: IacOutputFormatArg,
    /// Preview only without writing generated files.
    #[arg(long)]
    pub dry_run: bool,
    /// Approve writing Terraform bundle files.
    #[arg(long)]
    pub yes: bool,
    /// Print generated IaC files to stdout instead of writing to disk.
    #[arg(long, conflicts_with = "out")]
    pub print: bool,
    /// Emit JSON report.
    #[arg(long = "json-report", visible_alias = "json")]
    pub json_report: bool,
}

#[derive(Debug, Args)]
pub struct PriceArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to price (defaults to first page).
    #[arg(long)]
    pub page: Option<String>,
    /// RAM-only What-If override (`NODE_ID=sku:<SKU>`, `NODE_ID=qty:<N>`, or `NODE_ID=sku:<SKU>,qty:<N>`).
    #[arg(long = "what-if", value_name = "NODE=SPEC")]
    pub what_if: Vec<String>,
    /// Compare estimated cost delta against another `.p2a.yaml`/`.p2a.json` baseline/proposed file.
    #[arg(long, value_name = "FILE")]
    pub compare: Option<PathBuf>,
    /// Advisory monthly cost ceiling in USD (`min` tightening with workspace policy).
    #[arg(long)]
    pub budget: Option<f64>,
    /// Fetch live online AWS pricing when built with `--features aws-live`.
    #[arg(long)]
    pub online: bool,
    /// Optional cooperative deadline in milliseconds for `--online` (`exit 130` on timeout).
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Optional AWS region override.
    #[arg(long)]
    pub region: Option<String>,
    /// Optional AWS profile name for `--online` AWS Price List API pricing.
    #[arg(long)]
    pub profile: Option<String>,
    /// Workload preset (`dev_mvp` | `staging` | `production` | `custom`; default `production`).
    #[arg(long)]
    pub workload: Option<String>,
    /// Bypass SQLite v9 quote cache when using `--online`.
    #[arg(long)]
    pub force_refresh: bool,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct PricingSyncArgs {
    /// Comma-separated AWS regions to sync (default `us-east-1,ap-southeast-1,eu-west-1`).
    #[arg(long, default_value = "us-east-1,ap-southeast-1,eu-west-1")]
    pub regions: String,
    /// Comma-separated AWS ServiceCodes to sync (empty = all core 14 services).
    #[arg(long)]
    pub services: Option<String>,
    /// Optional cooperative deadline in milliseconds.
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit JSON sync report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct SimulateArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to simulate (defaults to first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Deterministic RNG seed.
    #[arg(long, default_value_t = 42)]
    pub seed: u64,
    /// Maximum discrete events budget (1..=500000).
    #[arg(long, default_value_t = 50_000)]
    pub max_events: u64,
    /// Number of synthetic requests to inject.
    #[arg(long, default_value_t = 200)]
    pub requests: u32,
    /// Optional cooperative deadline in milliseconds (`exit 130` on timeout).
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit JSON SimulationRun report.
    #[arg(long)]
    pub json: bool,
}

pub fn run_terraform(args: TerraformArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_compute_runtime(global)?;
    if !args.dry_run {
        if let Some(dir) = args.out.as_deref() {
            let _ = runtime.preflight_output_dir(dir)?;
        }
    }
    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let mut val_opts = ExportArchitectureRequest::default().validator_options;
    val_opts.strict_aws = args.strict_aws;
    val_opts.include_best_practices = true;

    let bundle = runtime
        .read_services()
        .generate_iac_bundle(
            &doc,
            args.page.as_deref(),
            args.format.to_target_format(),
            val_opts,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.print && !args.json_report {
        let comment = match args.format {
            IacOutputFormatArg::Cdk => "//",
            IacOutputFormatArg::Terraform | IacOutputFormatArg::Cloudformation => "#",
        };
        for (fname, content) in &bundle.files {
            println!("{comment} === {fname} ===");
            println!("{content}");
        }
        return Ok(());
    }

    let approved_out = if !args.dry_run {
        match args.out.as_deref() {
            Some(dir) => {
                let preview_line = format!(
                    "IaC bundle preview: {} file(s) ({}), mapped_resources={}, warnings={}",
                    bundle.files.len(),
                    bundle.files.keys().cloned().collect::<Vec<_>>().join(", "),
                    bundle.mapped_resources.len(),
                    bundle.warnings.len()
                );
                if args.json_report {
                    if !global.suppress_stderr_text() {
                        eprintln!("{preview_line}");
                    }
                } else {
                    println!("{preview_line}");
                }
                let writer = composition::build_output_writer(global)?;
                let approved =
                    writer.prepare_output_dir(dir, args.yes, true, "write Terraform HCL bundle")?;
                Some((writer, approved))
            }
            None => None,
        }
    } else {
        None
    };

    if let Some((writer, dir)) = approved_out.as_ref() {
        let staged_files: BTreeMap<String, Vec<u8>> = bundle
            .files
            .iter()
            .map(|(fname, content)| (fname.clone(), content.as_bytes().to_vec()))
            .collect();
        writer.write_directory_staged(dir, &staged_files)?;
    }
    if args.json_report || args.out.is_none() || args.dry_run {
        let report = serde_json::json!({
            "provenance": bundle.provenance,
            "files": bundle.files.keys().collect::<Vec<_>>(),
            "mapped_resources": bundle.mapped_resources,
            "unmapped_ids": bundle.unmapped_ids,
            "warnings": bundle.warnings,
            "requires_approval": bundle.requires_approval,
        });
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}

pub fn run_price(
    args: PriceArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.online && args.compare.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --online with --compare",
        ));
    }
    let what_if_overrides = parse_what_if_overrides(&args.what_if)?;
    let options = PricingEstimateOptions {
        region: args.region.clone(),
        page_id: args.page.clone(),
        what_if_overrides,
        workload_preset: WorkloadPreset::from_str_opt(args.workload.as_deref()),
        force_refresh: args.force_refresh,
    };

    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let compare_doc = match args.compare.as_deref() {
        Some(path) => Some(load_document_from_path(path)?),
        None => None,
    };
    let runtime = composition::build_compute_runtime(global)?;
    let (effective_budget, policy_snapshot) = resolve_price_budget_policy(&runtime, args.budget)?;

    if let Some(other_doc) = compare_doc.as_ref() {
        let delta = runtime
            .read_services()
            .compute_pricing_delta_with_options(&doc, other_doc, &options)
            .map_err(|err| CliFailure::from_application_error(&err))?;
        verify_policy_snapshot_unchanged(&runtime, &policy_snapshot)?;
        if args.json {
            let pretty = serde_json::to_string_pretty(&delta)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{pretty}");
        } else {
            println!(
                "Pricing delta ({}, {}): before=${:.2}/mo -> after=${:.2}/mo (delta={:+.2}/mo, {:+.1}%)",
                delta.before_estimate.region,
                delta.before_estimate.currency,
                delta.before_estimate.total_monthly_usd_est,
                delta.proposed_estimate.total_monthly_usd_est,
                delta.delta_monthly_usd,
                delta.percentage_delta
            );
            for line in &delta.assumptions_changed {
                println!("  {line}");
            }
        }
        return Ok(());
    }

    if args.online {
        if !runtime.read_services().has_cloud_pricing() {
            return Err(CliFailure::runtime(
                "UNSUPPORTED: online AWS pricing port is unavailable (compile with `--features aws-live`)",
            ));
        }
        let (outcome, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
            let rt_ref = &runtime;
            let doc_ref = &doc;
            let opts_ref = &options;
            let profile_ref = args.profile.as_deref();
            async move {
                rt_ref
                    .read_services()
                    .estimate_online_cost_with_profile(
                        doc_ref,
                        opts_ref,
                        profile_ref,
                        cancel.as_ref(),
                    )
                    .await
            }
        })?;
        verify_policy_snapshot_unchanged(&runtime, &policy_snapshot)?;
        let budget_eval = evaluate_budget_against_pricing(&outcome.report, effective_budget);
        if args.json {
            let val = serde_json::to_value(&outcome)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            let pretty = attach_budget_evaluation_json(val, &budget_eval)?;
            println!("{pretty}");
        } else {
            println!(
                "Online AWS pricing ({}, {}): ${:.2}/mo (offline baseline=${:.2}/mo, quoted={}, fallback={})",
                outcome.report.region,
                outcome.report.currency,
                outcome.report.total_monthly_usd_est,
                outcome.offline_baseline.total_monthly_usd_est,
                outcome.live_quoted_nodes.len(),
                outcome.fallback_nodes.len()
            );
            print_budget_summary_line(&budget_eval);
        }
        return Ok(());
    }

    let report = estimate_offline_for_page(&doc, &options)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    verify_policy_snapshot_unchanged(&runtime, &policy_snapshot)?;
    let budget_eval = evaluate_budget_against_pricing(&report, effective_budget);
    if args.json {
        let val =
            serde_json::to_value(&report).map_err(|err| CliFailure::runtime(err.to_string()))?;
        let pretty = attach_budget_evaluation_json(val, &budget_eval)?;
        println!("{pretty}");
    } else {
        print_pricing_bom_table(&report, &budget_eval);
    }
    Ok(())
}

pub fn run_simulate(
    args: SimulateArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let runtime = composition::build_compute_runtime(global)?;
    let sim_cfg = serde_json::from_value(serde_json::json!({
        "page_id": args.page,
        "seed": args.seed,
        "initial_requests": args.requests,
        "max_events": args.max_events,
        "mode": "pure"
    }))
    .map_err(|err| CliFailure::runtime(format!("invalid simulation config: {err}")))?;

    let (outcome, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
        let simulation = runtime.read_services().to_owned_reader();
        let doc_owned = doc.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                simulation.simulate_architecture(
                    &doc_owned,
                    &sim_cfg,
                    Default::default(),
                    cancel.as_ref(),
                )
            })
            .await
            .map_err(|err| ApplicationError::InvalidInput {
                code: "SIMULATION_TASK_FAILED",
                message: format!("simulation task join error: {err}"),
            })?
        }
    })?;
    let run = outcome.run;
    if args.json {
        let pretty = serde_json::to_string_pretty(&run)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Simulation {} status={} events={} p50={}ms p95={}ms errors={}",
            run.run_id,
            format_sim_status(run.status),
            run.metrics["events_processed"],
            run.metrics["p50_latency_ms"],
            run.metrics["p95_latency_ms"],
            run.metrics["errors"]
        );
        print_simulation_tables(&run);
    }
    Ok(())
}

pub fn run_pricing_sync(
    args: PricingSyncArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let runtime = composition::build_pricing_sync_runtime(global)?;
    let regions: Vec<String> = args
        .regions
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let services: Vec<String> = args
        .services
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let request = BulkPricingSyncRequest {
        regions,
        services,
        base_url_override: None,
    };
    let (result, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
        let rt_ref = &runtime;
        async move {
            rt_ref
                .read_services()
                .sync_official_bulk_pricing(request, cancel.as_ref())
                .await
        }
    })?;
    if args.json {
        let pretty = serde_json::to_string_pretty(&result)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "AWS bulk pricing synced: regions={:?} services={} skus={} publication_date={} hash={} ({})",
            result.regions,
            result.service_count,
            result.sku_count,
            result.publication_date,
            result.content_hash,
            result.snapshot_path_redacted
        );
        for warning in &result.warnings {
            eprintln!("Warning: {warning}");
        }
        if !result.failed_services.is_empty() {
            eprintln!("Failed services: {}", result.failed_services.join(", "));
        }
    }
    Ok(())
}

#[derive(Debug, clap::Subcommand)]
pub enum PricingCommands {
    /// Sync official AWS Public Bulk Price List snapshot into local offline cache.
    Sync(PricingSyncArgs),
}

pub fn run_pricing(
    command: PricingCommands,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    match command {
        PricingCommands::Sync(args) => run_pricing_sync(args, global, tokio_rt),
    }
}

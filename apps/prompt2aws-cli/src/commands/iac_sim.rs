//! `terraform`, `price`, and `simulate` CLI subcommands (`CLI-0`, `CLI-5`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Args, ValueEnum};
use p2a_application::{
    estimate_offline_for_page, ApplicationError, ExportArchitectureRequest, IacTargetFormat,
    PricingEstimateOptions, PricingWhatIfNodeOverride,
};

use crate::commands::input::{load_document_from_path, InputTargetArgs};
use crate::commands::output::load_document_with_global;
use crate::commands::progress::run_cancellable_async;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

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
    /// Emit JSON report.
    #[arg(long)]
    pub json_report: bool,
}

#[derive(Debug, Args)]
pub struct PriceArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to price (defaults to first page; incompatible with `--online`).
    #[arg(long)]
    pub page: Option<String>,
    /// RAM-only What-If override (`NODE_ID=sku:<SKU>`, `NODE_ID=qty:<N>`, or `NODE_ID=sku:<SKU>,qty:<N>`).
    #[arg(long = "what-if", value_name = "NODE=SPEC")]
    pub what_if: Vec<String>,
    /// Compare estimated cost delta against another `.p2a.yaml`/`.p2a.json` baseline/proposed file.
    #[arg(long, value_name = "FILE")]
    pub compare: Option<PathBuf>,
    /// Fetch live online AWS pricing when built with `--features aws-live` (incompatible with `--page` / `--what-if`).
    #[arg(long)]
    pub online: bool,
    /// Optional cooperative deadline in milliseconds for `--online` (`exit 130` on timeout).
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Optional AWS region override.
    #[arg(long)]
    pub region: Option<String>,
    /// Emit JSON report.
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

fn parse_what_if_quantity(raw_qty: &str) -> Result<f64, CliFailure> {
    let parsed: f64 = raw_qty.trim().parse().map_err(|err| {
        CliFailure::runtime(format!("invalid --what-if quantity '{raw_qty}': {err}"))
    })?;
    if !parsed.is_finite() || !(0.0..=10_000.0).contains(&parsed) {
        return Err(CliFailure::runtime(format!(
            "invalid --what-if quantity '{raw_qty}': must be finite within 0..=10000"
        )));
    }
    Ok(parsed)
}

fn parse_what_if_overrides(
    specs: &[String],
) -> Result<BTreeMap<String, PricingWhatIfNodeOverride>, CliFailure> {
    let mut map: BTreeMap<String, PricingWhatIfNodeOverride> = BTreeMap::new();
    for raw in specs {
        if let Some((node_part, rest)) = raw.split_once('=') {
            let node_id = node_part.trim();
            if node_id.is_empty() || rest.trim().is_empty() {
                return Err(CliFailure::runtime(format!(
                    "invalid --what-if '{raw}': node ID and override value must not be empty"
                )));
            }
            let entry = map.entry(node_id.to_string()).or_default();
            for part in rest.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(sku) = part
                    .strip_prefix("sku:")
                    .or_else(|| part.strip_prefix("sku="))
                {
                    let trimmed = sku.trim();
                    if trimmed.is_empty() {
                        return Err(CliFailure::runtime(format!(
                            "invalid --what-if '{raw}': empty sku"
                        )));
                    }
                    entry.sku = Some(trimmed.to_string());
                } else if let Some(qty) = part
                    .strip_prefix("qty:")
                    .or_else(|| part.strip_prefix("qty="))
                {
                    entry.quantity = Some(parse_what_if_quantity(qty)?);
                } else {
                    entry.sku = Some(part.to_string());
                }
            }
        } else {
            let parts: Vec<&str> = raw.split(':').collect();
            if parts.len() < 2 || parts.len() > 3 {
                return Err(CliFailure::runtime(format!(
                    "invalid --what-if '{raw}': expected NODE_ID=sku:<SKU>|qty:<N> or <node_id>[:sku][:qty]"
                )));
            }
            let node_id = parts[0].trim();
            if node_id.is_empty() {
                return Err(CliFailure::runtime(format!(
                    "invalid --what-if '{raw}': node ID must not be empty"
                )));
            }
            let sku_part = parts[1].trim();
            let qty_part = parts.get(2).map(|s| s.trim()).unwrap_or("");
            if sku_part.is_empty() && qty_part.is_empty() {
                return Err(CliFailure::runtime(format!(
                    "invalid --what-if '{raw}': specify sku and/or qty"
                )));
            }
            let entry = map.entry(node_id.to_string()).or_default();
            if !sku_part.is_empty() {
                entry.sku = Some(sku_part.to_string());
            }
            if !qty_part.is_empty() {
                entry.quantity = Some(parse_what_if_quantity(qty_part)?);
            }
        }
    }
    Ok(map)
}

pub fn run_terraform(args: TerraformArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let approved_dir = if !args.dry_run {
        match args.out.as_deref() {
            Some(dir) => Some(runtime.prepare_output_dir(
                dir,
                args.yes,
                true,
                "write Terraform HCL bundle",
            )?),
            None => None,
        }
    } else {
        None
    };
    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let mut val_opts = ExportArchitectureRequest::default().validator_options;
    val_opts.strict_aws = args.strict_aws;
    val_opts.include_best_practices = true;

    let bundle = runtime
        .services
        .iac
        .generate_iac_bundle(
            &doc,
            args.page.as_deref(),
            args.format.to_target_format(),
            val_opts,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if let Some(dir) = approved_dir.as_deref() {
        let staged_files: BTreeMap<String, Vec<u8>> = bundle
            .files
            .iter()
            .map(|(fname, content)| (fname.clone(), content.as_bytes().to_vec()))
            .collect();
        runtime.write_directory_staged(dir, &staged_files)?;
    }
    if args.json_report || args.out.is_none() {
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
    };

    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let compare_doc = match args.compare.as_deref() {
        Some(path) => Some(load_document_from_path(path)?),
        None => None,
    };
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;

    if let Some(other_doc) = compare_doc.as_ref() {
        let delta = runtime
            .services
            .compute_pricing_delta_with_options(&doc, other_doc, &options)
            .map_err(|err| CliFailure::from_application_error(&err))?;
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
        if options
            .page_id
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
            || !options.what_if_overrides.is_empty()
        {
            return Err(CliFailure::runtime(
                "UNSUPPORTED_OPTION: --online pricing does not support --page or --what-if overrides",
            ));
        }
        let port = runtime.services.cloud_pricing.as_ref().ok_or_else(|| {
            CliFailure::runtime(
                "UNSUPPORTED: online AWS pricing port is unavailable (compile with `--features aws-live`)",
            )
        })?;
        let (outcome, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
            let services = &runtime.services;
            let doc_ref = &doc;
            let opts_ref = &options;
            let port_ref = port.as_ref();
            async move {
                services
                    .estimate_online_cost_with_options(doc_ref, opts_ref, port_ref, cancel.as_ref())
                    .await
            }
        })?;
        if args.json {
            let pretty = serde_json::to_string_pretty(&outcome)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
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
        }
        return Ok(());
    }

    let report = estimate_offline_for_page(&doc, &options)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if args.json {
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Estimated monthly AWS cost ({}, {}): ${:.2} (range ${:.2} - ${:.2}) [source: {}]",
            report.region,
            report.currency,
            report.total_monthly_usd_est,
            report.total_monthly_usd_min,
            report.total_monthly_usd_max,
            report.price_source
        );
        if !report.unpriced_node_ids.is_empty() {
            println!("Unpriced nodes: {}", report.unpriced_node_ids.join(", "));
        }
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
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let sim_cfg = serde_json::from_value(serde_json::json!({
        "page_id": args.page,
        "seed": args.seed,
        "initial_requests": args.requests,
        "max_events": args.max_events,
        "mode": "pure"
    }))
    .map_err(|err| CliFailure::runtime(format!("invalid simulation config: {err}")))?;

    let (outcome, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
        let services = Arc::clone(&runtime.services);
        let doc_owned = doc.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                services.simulation.simulate_architecture(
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
            "Simulation {} status={:?} events={} p50={}ms p95={}ms errors={}",
            run.run_id,
            run.status,
            run.metrics["events_processed"],
            run.metrics["p50_latency_ms"],
            run.metrics["p95_latency_ms"],
            run.metrics["errors"]
        );
    }
    Ok(())
}

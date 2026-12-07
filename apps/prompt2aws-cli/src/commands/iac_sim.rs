//! `terraform`, `price`, and `simulate` CLI subcommands (`CLI-0`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::{Args, ValueEnum};
use p2a_application::IacTargetFormat;
use p2a_ports::NeverCancelled;

use crate::commands::input::{load_document_from_target, InputTargetArgs};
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
    /// Deterministic RNG seed.
    #[arg(long, default_value_t = 42)]
    pub seed: u64,
    /// Maximum discrete events budget (1..=500000).
    #[arg(long, default_value_t = 50_000)]
    pub max_events: u64,
    /// Number of synthetic requests to inject.
    #[arg(long, default_value_t = 200)]
    pub requests: u32,
    /// Emit JSON SimulationRun report.
    #[arg(long)]
    pub json: bool,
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
    let doc = load_document_from_target(input_target)?;
    let bundle = runtime
        .services
        .iac
        .generate_iac_bundle(
            &doc,
            None,
            args.format.to_target_format(),
            Default::default(),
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

pub fn run_price(args: PriceArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_from_target(input_target)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let report = runtime
        .services
        .pricing
        .estimate_offline(&doc, args.region.as_deref())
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

pub fn run_simulate(args: SimulateArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_from_target(input_target)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let sim_cfg = serde_json::from_value(serde_json::json!({
        "page_id": serde_json::Value::Null,
        "seed": args.seed,
        "initial_requests": args.requests,
        "max_events": args.max_events,
        "mode": "pure"
    }))
    .map_err(|err| CliFailure::runtime(format!("invalid simulation config: {err}")))?;
    let outcome = runtime
        .services
        .simulation
        .simulate_architecture(&doc, &sim_cfg, Default::default(), &NeverCancelled)
        .map_err(|err| CliFailure::from_application_error(&err))?;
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

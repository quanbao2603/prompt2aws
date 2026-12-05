//! `terraform`, `price`, `simulate`, `review`, `guardrails`, `iac`, and `sync` CLI subcommands.

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::{Args, ValueEnum};
use p2a_application::IacTargetFormat;
use p2a_ports::NeverCancelled;

use crate::commands::output::load_document;
use crate::commands::CliFailure;
use crate::composition::{self, CliRuntimeOptions};
use crate::eca_cmd;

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
    /// Path to the architecture document file.
    pub file: PathBuf,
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
    /// Path to the architecture document file.
    pub file: PathBuf,
    /// Optional AWS region override.
    #[arg(long)]
    pub region: Option<String>,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct SimulateArgs {
    /// Path to the architecture document file.
    pub file: PathBuf,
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

#[derive(Debug, Args)]
pub struct ReviewArgs {
    /// Path to `.p2a.yaml` or `.p2a.json`.
    pub file: PathBuf,
    /// Optional monthly USD budget threshold.
    #[arg(long)]
    pub budget: Option<f64>,
    /// Output format (markdown or json).
    #[arg(long, value_enum, default_value_t = eca_cmd::ReviewFormat::Markdown)]
    pub format: eca_cmd::ReviewFormat,
    /// Include NotApplicable rules explicitly for full audit trail.
    #[arg(long)]
    pub include_na: bool,
}

#[derive(Debug, Args)]
pub struct GuardrailsArgs {
    /// Path to `.p2a.yaml` or `.p2a.json`.
    pub file: PathBuf,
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

pub fn run_terraform(args: TerraformArgs) -> Result<(), CliFailure> {
    let doc = load_document(&args.file)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_only(None))
        .map_err(CliFailure::runtime)?;
    let bundle = runtime
        .services
        .iac
        .generate_iac_bundle(
            &doc,
            None,
            args.format.to_target_format(),
            Default::default(),
        )
        .map_err(|err| CliFailure::validation(err.to_string()))?;

    if let Some(dir) = args.out.as_deref() {
        if !args.dry_run {
            if !args.yes {
                return Err(CliFailure::validation(
                    "writing Terraform HCL files requires explicit --yes approval (never runs apply)",
                ));
            }
            let staged_files: BTreeMap<String, Vec<u8>> = bundle
                .files
                .iter()
                .map(|(fname, content)| (fname.clone(), content.as_bytes().to_vec()))
                .collect();
            runtime
                .write_directory_staged(dir, &staged_files)
                .map_err(CliFailure::runtime)?;
        }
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

pub fn run_price(args: PriceArgs) -> Result<(), CliFailure> {
    let doc = load_document(&args.file)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_only(None))
        .map_err(CliFailure::runtime)?;
    let report = runtime
        .services
        .pricing
        .estimate_offline(&doc, args.region.as_deref())
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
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

pub fn run_simulate(args: SimulateArgs) -> Result<(), CliFailure> {
    let doc = load_document(&args.file)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_only(None))
        .map_err(CliFailure::runtime)?;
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
        .map_err(|err| CliFailure::validation(err.to_string()))?;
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

pub fn run_review(args: ReviewArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_only(None))
        .map_err(CliFailure::runtime)?;
    eca_cmd::handle_review(
        &runtime.services,
        &args.file,
        args.budget,
        args.format,
        args.include_na,
    )
    .map_err(CliFailure::validation)
}

pub fn run_guardrails(args: GuardrailsArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_only(None))
        .map_err(CliFailure::runtime)?;
    let passed = eca_cmd::handle_guardrails(
        &runtime.services,
        &args.file,
        args.strict,
        args.budget,
        args.json,
    )
    .map_err(CliFailure::validation)?;
    if !passed {
        return Err(CliFailure::validation(
            "architecture guardrails check blocked due to open findings",
        ));
    }
    Ok(())
}

pub fn run_iac(command: eca_cmd::IacCommands) -> Result<(), CliFailure> {
    let iac_cli_binary = match &command {
        eca_cmd::IacCommands::Validate { terraform_cli, .. } => terraform_cli.clone(),
        eca_cmd::IacCommands::Import { .. } => None,
    };
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::for_iac(iac_cli_binary))
        .map_err(CliFailure::runtime)?;
    let passed = eca_cmd::handle_iac_command(&runtime.services, command, &|target, bytes| {
        runtime.write_file_atomic(target, bytes)
    })
    .map_err(CliFailure::validation)?;
    if !passed {
        return Err(CliFailure::validation("IaC validation failed"));
    }
    Ok(())
}

pub fn run_sync(command: eca_cmd::SyncCommands) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_only(None))
        .map_err(CliFailure::runtime)?;
    eca_cmd::handle_sync_command(&runtime.services, command).map_err(CliFailure::validation)
}

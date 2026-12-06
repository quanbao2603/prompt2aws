//! Thin CLI entrypoint parsing arguments and dispatching to `commands::*` (`AGENTS.md` §10).
//!
//! `composition.rs` remains the SOLE module in `prompt2aws-cli` importing `p2a_infrastructure`.

mod auth_cmd;
mod commands;
mod composition;
mod eca_cmd;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

use crate::commands::ai::{EditArgs, GenerateArgs};
use crate::commands::discover::DiscoverArgs;
use crate::commands::iac_sim::{
    GuardrailsArgs, PriceArgs, ReviewArgs, SimulateArgs, TerraformArgs,
};
use crate::commands::icons::IconsCommands;
use crate::commands::import_export::{ExportJsonSchemaArgs, ImportCommands};
use crate::commands::render::{LayoutArgs, RenderArgs};
use crate::commands::validate::{FingerprintArgs, FormatArgs, ValidateArgs};
use crate::commands::vision_score::VisionScoreArgs;
use crate::commands::CliFailure;
use crate::composition::CliRuntimeOptions;

#[derive(Debug, Parser)]
#[command(
    name = "prompt2aws",
    version,
    about = "AWS-first semantic architecture CLI (schema, catalog sync, AWS scope validator)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Validate a .p2a.yaml or .p2a.json document across schema, catalog, AWS scope, and best practices.
    Validate(ValidateArgs),
    /// Validate and compute deterministic compound layout and orthogonal edge routes.
    Layout(LayoutArgs),
    /// Print canonical topology, layout, and full SHA-256 fingerprints.
    Fingerprint(FingerprintArgs),
    /// Print a deterministically canonicalized representation of a document.
    Format(FormatArgs),
    /// Export generated JSON Schema projections derived from canonical Rust types.
    ExportJsonSchema(ExportJsonSchemaArgs),
    /// Manage BYOK AI provider credentials in the OS Keyring (never writes keys to disk or logs).
    Auth {
        #[command(subcommand)]
        command: auth_cmd::AuthCommands,
    },
    /// Manage AWS Architecture Icons catalog (sync, update cache, search, inspect).
    Icons {
        #[command(subcommand)]
        command: IconsCommands,
    },
    /// Validate, lay out, and export a document to SVG / PNG / Draw.io / Mermaid.
    Render(RenderArgs),
    /// Import a Draw.io file and write the resulting canonical document preview.
    Import {
        #[command(subcommand)]
        command: ImportCommands,
    },
    /// Generate a new canonical AWS architecture document from a natural-language prompt.
    Generate(GenerateArgs),
    /// Surgically edit an existing architecture document via semantic AI patch (preserves layout_overrides).
    Edit(EditArgs),
    /// Read-only AWS / MiniStack resource discovery preview (requires approval before write).
    Discover(DiscoverArgs),
    /// Generate offline deterministic Terraform HCL baseline (never runs terraform apply).
    Terraform(TerraformArgs),
    /// Estimate monthly AWS cost offline (never mutates the document).
    Price(PriceArgs),
    /// Run bounded, deterministic local discrete-event simulation (never mutates the document).
    Simulate(SimulateArgs),
    /// Run a 6-pillar AWS Well-Architected & Security/Cost review on a canonical document.
    Review(ReviewArgs),
    /// Evaluate realtime security & cost guardrails (exits non-zero when blocked).
    Guardrails(GuardrailsArgs),
    /// Validate or import Terraform HCL, Terraform JSON state/plan, and CloudFormation/CDK templates.
    Iac {
        #[command(subcommand)]
        command: eca_cmd::IacCommands,
    },
    /// Compare diagrams with external IaC sources and generate approval-gated bi-directional proposals.
    Sync {
        #[command(subcommand)]
        command: eca_cmd::SyncCommands,
    },
    /// Internal benchmark scorer aggregating batch JSON outputs into suite JSON and Markdown reports.
    #[command(hide = true)]
    VisionScore(VisionScoreArgs),
}

fn run(cli: Cli, tokio_rt: &tokio::runtime::Runtime) -> Result<(), CliFailure> {
    match cli.command {
        Commands::Auth { command } => {
            let runtime = composition::build_cli_runtime(CliRuntimeOptions::for_auth())
                .map_err(CliFailure::runtime)?;
            auth_cmd::run_auth_cli(command, runtime.services.secret_store.as_ref())
                .map_err(CliFailure::runtime)
        }
        Commands::Validate(args) => commands::validate::run_validate(args),
        Commands::Layout(args) => commands::render::run_layout(args),
        Commands::Fingerprint(args) => commands::validate::run_fingerprint(args),
        Commands::Format(args) => commands::validate::run_format(args),
        Commands::ExportJsonSchema(args) => commands::import_export::run_export_json_schema(args),
        Commands::Icons { command } => commands::icons::run_icons(command),
        Commands::Render(args) => commands::render::run_render(args),
        Commands::Import { command } => commands::import_export::run_import(command),
        Commands::Generate(args) => commands::ai::run_generate(args, tokio_rt),
        Commands::Edit(args) => commands::ai::run_edit(args, tokio_rt),
        Commands::Discover(args) => commands::discover::run_discover(args, tokio_rt),
        Commands::Terraform(args) => commands::iac_sim::run_terraform(args),
        Commands::Price(args) => commands::iac_sim::run_price(args),
        Commands::Simulate(args) => commands::iac_sim::run_simulate(args),
        Commands::Review(args) => commands::iac_sim::run_review(args),
        Commands::Guardrails(args) => commands::iac_sim::run_guardrails(args),
        Commands::Iac { command } => commands::iac_sim::run_iac(command),
        Commands::Sync { command } => commands::iac_sim::run_sync(command),
        Commands::VisionScore(args) => commands::vision_score::run_vision_score(args),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let tokio_rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("error: failed initializing Tokio runtime: {err}");
            return ExitCode::from(2);
        }
    };
    match run(cli, &tokio_rt) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("error: {}", failure.message);
            ExitCode::from(failure.code)
        }
    }
}

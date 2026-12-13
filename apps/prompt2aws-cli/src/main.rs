//! Thin CLI entrypoint parsing arguments and dispatching to `commands::*` (`AGENTS.md` §10).
//!
//! `composition.rs` remains the SOLE module in `prompt2aws-cli` importing `p2a_infrastructure`.

mod auth_cmd;
mod commands;
mod composition;
mod composition_opts;
mod composition_ws_fs;

use std::ffi::OsString;
use std::process::ExitCode;

use clap::{CommandFactory as _, Parser, Subcommand};
use p2a_application::redact_chat_text;

use crate::commands::ai::{EditArgs, GenerateArgs};
use crate::commands::ask::AskArgs;
use crate::commands::discover::DiscoverArgs;
use crate::commands::distill::DistillArgs;
use crate::commands::docs::DocsCommands;
use crate::commands::doctor::DoctorArgs;
use crate::commands::eca_iac::IacCommands;
use crate::commands::eca_review::{GuardrailsArgs, ReviewArgs};
use crate::commands::eca_sync::SyncCommands;
use crate::commands::handoff::OpenArgs;
use crate::commands::iac_sim::{PriceArgs, SimulateArgs, TerraformArgs};
use crate::commands::icons::IconsCommands;
use crate::commands::import_export::{ExportJsonSchemaArgs, ImportCommands};
use crate::commands::init::InitArgs;
use crate::commands::mcp_config::McpConfigArgs;
use crate::commands::models::ModelsCommands;
use crate::commands::policy::PolicyCommands;
use crate::commands::proposals::ProposalsCommands;
use crate::commands::render::{LayoutArgs, RenderArgs};
use crate::commands::validate::{FingerprintArgs, FormatArgs, ValidateArgs};
use crate::commands::vision_score::VisionScoreArgs;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::CliRuntimeOptions;

#[derive(Debug, Parser)]
#[command(
    name = "prompt2aws",
    version,
    about = "AWS-first semantic architecture CLI (schema, catalog sync, AWS scope validator)"
)]
struct Cli {
    #[command(flatten)]
    global: GlobalCliArgs,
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
    /// Ask a read-only architecture question without generating patches or mutating state.
    Ask(AskArgs),
    /// Distill a raw specification into a concise Markdown Architecture Brief (zero DB/document writes).
    Distill(DistillArgs),
    /// Manage persistent custom AI model profiles and test connectivity.
    Models {
        #[command(subcommand)]
        command: ModelsCommands,
    },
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
        command: IacCommands,
    },
    /// Compare diagrams with external IaC sources and generate approval-gated bi-directional proposals.
    Sync {
        #[command(subcommand)]
        command: SyncCommands,
    },
    /// Inspect, approve, or reject pending AI/restore/delete/drift proposals.
    Proposals {
        #[command(subcommand)]
        command: ProposalsCommands,
    },
    /// Instantiate a built-in canonical AWS sample template (never creates a database).
    Init(InitArgs),
    /// Manage persisted workspace documents, versions, diffs, and pages (Git <-> SQLite bridge).
    #[command(alias = "workspace")]
    Docs {
        #[command(subcommand)]
        command: DocsCommands,
    },
    /// Pure read-only workspace, database, catalog, BYOK, AWS profile, and PATH tool diagnostics.
    Doctor(DoctorArgs),
    /// Print ready-to-paste JSON MCP configuration for Claude, Cursor, Windsurf, VS Code, Claude Code, or Antigravity (read-only).
    McpConfig(McpConfigArgs),
    /// Generate shell completion scripts (bash, zsh, fish, powershell, elvish; read-only).
    Completions {
        /// Target shell for completion script generation.
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Inspect companion server runtime descriptor and emit a deep-link Web Canvas handoff URL (read-existing, zero subprocesses).
    Open(OpenArgs),
    /// Manage workspace-local `.prompt2aws/mcp-policy.yaml` rules and governance checks.
    Policy {
        #[command(subcommand)]
        command: PolicyCommands,
    },
    /// Internal benchmark scorer aggregating batch JSON outputs into suite JSON and Markdown reports.
    #[command(hide = true)]
    VisionScore(VisionScoreArgs),
}

fn run(cli: Cli, tokio_rt: &tokio::runtime::Runtime) -> Result<(), CliFailure> {
    let global = &cli.global;
    match cli.command {
        Commands::Auth { command } => {
            let runtime = composition::build_cli_runtime(CliRuntimeOptions::for_auth(global))?;
            auth_cmd::run_auth_cli(command, runtime.services.as_ref(), tokio_rt)
        }
        Commands::Validate(args) => commands::validate::run_validate(args, global, tokio_rt),
        Commands::Layout(args) => commands::render::run_layout(args, global),
        Commands::Fingerprint(args) => commands::validate::run_fingerprint(args, global),
        Commands::Format(args) => commands::validate::run_format(args, global),
        Commands::ExportJsonSchema(args) => commands::import_export::run_export_json_schema(args),
        Commands::Icons { command } => commands::icons::run_icons(command, global),
        Commands::Render(args) => commands::render::run_render(args, global, tokio_rt),
        Commands::Import { command } => commands::import_export::run_import(command, global),
        Commands::Generate(args) => commands::ai::run_generate(args, global, tokio_rt),
        Commands::Edit(args) => commands::ai::run_edit(args, global, tokio_rt),
        Commands::Ask(args) => commands::ask::run_ask(args, global, tokio_rt),
        Commands::Distill(args) => commands::distill::run_distill(args, global, tokio_rt),
        Commands::Models { command } => commands::models::run_models(command, global, tokio_rt),
        Commands::Discover(args) => commands::discover::run_discover(args, global, tokio_rt),
        Commands::Terraform(args) => commands::iac_sim::run_terraform(args, global),
        Commands::Price(args) => commands::iac_sim::run_price(args, global, tokio_rt),
        Commands::Simulate(args) => commands::iac_sim::run_simulate(args, global, tokio_rt),
        Commands::Review(args) => commands::eca_review::run_review(args, global),
        Commands::Guardrails(args) => commands::eca_review::run_guardrails(args, global),
        Commands::Iac { command } => commands::eca_iac::run_iac(command, global),
        Commands::Sync { command } => commands::eca_sync::run_sync(command, global),
        Commands::Proposals { command } => commands::proposals::run_proposals(command, global),
        Commands::Init(args) => commands::init::run_init(args, global),
        Commands::Docs { command } => commands::docs::run_docs(command, global),
        Commands::Doctor(args) => commands::doctor::run_doctor(args, global),
        Commands::McpConfig(args) => commands::mcp_config::run_mcp_config(args, global),
        Commands::Completions { shell } => {
            commands::completions::run_completions(shell, Cli::command())
        }
        Commands::Open(args) => commands::handoff::run_open(args, global),
        Commands::Policy { command } => commands::policy::run_policy(command, global),
        Commands::VisionScore(args) => commands::vision_score::run_vision_score(args, global),
    }
}

fn wants_json_errors_from_args<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut wants_json = false;
    let mut iter = args.into_iter().skip(1);
    while let Some(raw) = iter.next() {
        let os = raw.into();
        let arg = os.to_string_lossy();
        if arg == "--" {
            break;
        }
        if arg == "--error-format" {
            if let Some(next_raw) = iter.next() {
                let next_os = next_raw.into();
                wants_json = next_os.to_string_lossy().eq_ignore_ascii_case("json");
            }
        } else if let Some(val) = arg.strip_prefix("--error-format=") {
            wants_json = val.eq_ignore_ascii_case("json");
        }
    }
    wants_json
}

fn emit_cli_failure(failure: &CliFailure, json_errors: bool) {
    if json_errors {
        eprintln!("{}", failure.to_json_envelope_line());
    } else {
        eprintln!("error: {}", redact_chat_text(&failure.message));
    }
}

fn main() -> ExitCode {
    let raw_json_errors = wants_json_errors_from_args(std::env::args_os());
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(clap_err) => {
            if clap_err.exit_code() == 0 {
                let _ = clap_err.print();
                return ExitCode::SUCCESS;
            }
            if raw_json_errors {
                let failure = CliFailure::usage(clap_err.to_string().trim().to_string());
                emit_cli_failure(&failure, true);
                return ExitCode::from(failure.code);
            }
            let _ = clap_err.print();
            return ExitCode::from(clap_err.exit_code() as u8);
        }
    };
    let json_errors = cli.global.is_json_errors();
    let tokio_rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            let failure = CliFailure::runtime(format!("failed initializing Tokio runtime: {err}"));
            emit_cli_failure(&failure, json_errors);
            return ExitCode::from(failure.code);
        }
    };
    match run(cli, &tokio_rt) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            emit_cli_failure(&failure, json_errors);
            ExitCode::from(failure.code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clap_command_tree_has_no_conflicts() {
        Cli::command().debug_assert();
    }

    #[test]
    fn detects_raw_error_format_json_before_and_after_subcommand() {
        assert!(wants_json_errors_from_args([
            "prompt2aws",
            "--error-format",
            "json",
            "validate",
            "--bogus"
        ]));
        assert!(wants_json_errors_from_args([
            "prompt2aws",
            "validate",
            "--bogus",
            "--error-format=json"
        ]));
        assert!(!wants_json_errors_from_args([
            "prompt2aws",
            "--error-format",
            "json",
            "--error-format",
            "text",
            "validate"
        ]));
        assert!(!wants_json_errors_from_args([
            "prompt2aws",
            "validate",
            "--",
            "--error-format",
            "json"
        ]));
    }
}

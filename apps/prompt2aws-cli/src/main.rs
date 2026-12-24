//! Thin CLI entrypoint parsing arguments and dispatching to `commands::*` (`AGENTS.md` §10).
//!
//! `composition.rs` remains the SOLE module in `prompt2aws-cli` importing `p2a_infrastructure`.

mod browser_launch;
mod cli_types;
mod commands;
mod composition;
mod composition_access;
mod composition_builders;
mod composition_opts;
mod composition_read_services;
mod composition_writer;
mod composition_ws_fs;
mod fs_guard;
mod output_prompt;

use std::ffi::OsString;
use std::io::IsTerminal;
use std::process::ExitCode;

use clap::{CommandFactory as _, Parser, Subcommand};
use p2a_application::redact_chat_text;

use crate::commands::ai::{run_spec, EditArgs, GenerateArgs, SpecArgs, VisionScoreArgs};
use crate::commands::authoring::{
    AuthoringCommand, AutoLayoutArgs, ExportJsonSchemaArgs, FingerprintArgs, FormatArgs,
    ImportCommands, InitArgs, PatchArgs, ValidateArgs,
};
use crate::commands::cloud::{
    DiscoverArgs, PriceArgs, PricingCommands, SandboxCommands, SimulateArgs,
};
use crate::commands::config::{AuthCommands, ModelsCommands, PolicyCommands};
use crate::commands::docs::{DocsCommands, OpenArgs};
use crate::commands::iac::{IacCommands, SyncCommands, TerraformArgs};
use crate::commands::ops::{
    run_mcp_multicall, run_serve_multicall, run_update, DoctorArgs, IconsCommands, McpConfigArgs,
    McpMulticallArgs, ServeMulticallArgs, UpdateArgs,
};
use crate::commands::proposals::ProposalsCommands;
use crate::commands::render::{LayoutArgs, RenderArgs};
use crate::commands::review::{run_ci_check, CiCheckArgs, GuardrailsArgs, ReviewArgs};
use crate::commands::{CliFailure, GlobalCliArgs};

const HELP_COMMAND_GROUPS: &str = "\
Command Groups:
  Core Authoring         init, validate, layout, render, fingerprint, format, patch, auto-layout
  AI Architect           generate, edit, ask, distill
  Governance & Review    review, guardrails, price, pricing, simulate, spec, ci-check
  IaC & Drift            terraform, iac, sync, discover, sandbox
  Workspace & Proposals  docs, proposals, open, import, export-json-schema
  Setup & Integrations   setup, auth, models, icons, policy, mcp-config, mcp, serve, completions, doctor, update";

#[derive(Debug, Parser)]
#[command(
    name = "prompt2aws",
    version,
    about = "Local-first, AWS-first semantic architecture CLI (topology, layout, Well-Architected review, IaC/drift, MCP/Web handoff)",
    after_help = HELP_COMMAND_GROUPS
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
    /// Apply a deterministic non-AI TopologyPatch or LayoutPatch JSON (enforces CAS + Edit Gate).
    Patch(PatchArgs),
    /// Deterministically clear page layout overrides and recompute auto-layout (preserves topology_fingerprint).
    #[command(name = "auto-layout")]
    AutoLayout(AutoLayoutArgs),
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
        command: AuthCommands,
    },
    /// Manage AWS Architecture Icons catalog (sync, update cache, search, inspect).
    Icons {
        #[command(subcommand)]
        command: IconsCommands,
    },
    /// Validate, lay out, and export a document to SVG / PNG / PDF / Draw.io / Mermaid.
    Render(RenderArgs),
    /// Import a Draw.io, Mermaid, Terraform, Tfjson, or CloudFormation file into a canonical preview.
    Import {
        #[command(subcommand)]
        command: ImportCommands,
    },
    /// Generate a new canonical AWS architecture document from a natural-language prompt.
    Generate(GenerateArgs),
    /// Surgically edit an existing architecture document via semantic AI patch (preserves layout_overrides).
    Edit(EditArgs),
    /// Ask a read-only architecture question without generating patches or mutating state.
    Ask(crate::commands::ai::AskArgs),
    /// Distill a raw specification into a concise Markdown Architecture Brief (zero DB/document writes).
    Distill(crate::commands::ai::DistillArgs),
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
    /// Manage official AWS Public Bulk Price List snapshots for offline pricing.
    Pricing {
        #[command(subcommand)]
        command: PricingCommands,
    },
    /// Run bounded, deterministic local discrete-event simulation (never mutates the document).
    Simulate(SimulateArgs),
    /// Generate deterministic offline (or AI-enhanced) Markdown Architecture Specification from a diagram.
    Spec(SpecArgs),
    /// Plan, deploy, tear down, console, or hybrid-simulate local MiniStack sandbox resources (loopback-only).
    Sandbox {
        #[command(subcommand)]
        command: SandboxCommands,
    },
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
    /// TTY-only interactive first-run setup wizard (refuses cleanly in non-TTY CI).
    Setup(crate::commands::ops::SetupArgs),
    /// Check for official GitHub Releases updates, apply SHA-256 verified binary updates, or roll back.
    Update(UpdateArgs),
    /// Single-command monorepo CI pipeline (validate + review + guardrails + SARIF / PR comment).
    #[command(name = "ci-check")]
    CiCheck(CiCheckArgs),
    /// Multicall MCP stdio JSON-RPC server entrypoint (preserves standalone prompt2aws-mcp).
    Mcp(McpMulticallArgs),
    /// Multicall Local Web Canvas server entrypoint (preserves standalone prompt2aws-server).
    Serve(ServeMulticallArgs),
    /// Internal benchmark scorer aggregating batch JSON outputs into suite JSON and Markdown reports.
    #[command(hide = true)]
    VisionScore(VisionScoreArgs),
}

fn run(cli: Cli, tokio_rt: &tokio::runtime::Runtime) -> Result<(), CliFailure> {
    let global = &cli.global;
    let authoring = |c| commands::authoring::run_authoring(c, global, tokio_rt);
    match cli.command {
        Commands::Auth { command } => commands::config::run_auth_cli(command, global, tokio_rt),
        Commands::Validate(a) => authoring(AuthoringCommand::Validate(a)),
        Commands::Patch(a) => authoring(AuthoringCommand::Patch(a)),
        Commands::AutoLayout(a) => authoring(AuthoringCommand::AutoLayout(a)),
        Commands::Layout(args) => commands::render::run_layout(args, global),
        Commands::Fingerprint(a) => authoring(AuthoringCommand::Fingerprint(a)),
        Commands::Format(a) => authoring(AuthoringCommand::Format(a)),
        Commands::ExportJsonSchema(a) => authoring(AuthoringCommand::ExportJsonSchema(a)),
        Commands::Icons { command } => commands::ops::run_icons(command, global, tokio_rt),
        Commands::Render(args) => commands::render::run_render(args, global, tokio_rt),
        Commands::Import { command } => authoring(AuthoringCommand::Import(command)),
        Commands::Generate(args) => commands::ai::run_generate(args, global, tokio_rt),
        Commands::Edit(args) => commands::ai::run_edit(args, global, tokio_rt),
        Commands::Ask(args) => commands::ai::run_ask(args, global, tokio_rt),
        Commands::Distill(args) => commands::ai::run_distill(args, global, tokio_rt),
        Commands::Models { command } => commands::config::run_models(command, global, tokio_rt),
        Commands::Discover(args) => commands::cloud::run_discover(args, global, tokio_rt),
        Commands::Terraform(args) => commands::iac::run_terraform(args, global),
        Commands::Price(args) => commands::cloud::run_price(args, global, tokio_rt),
        Commands::Pricing { command } => commands::cloud::run_pricing(command, global, tokio_rt),
        Commands::Simulate(args) => commands::cloud::run_simulate(args, global, tokio_rt),
        Commands::Spec(args) => run_spec(args, global, tokio_rt),
        Commands::Sandbox { command } => commands::cloud::run_sandbox(command, global, tokio_rt),
        Commands::Review(args) => commands::review::run_review(args, global, tokio_rt),
        Commands::Guardrails(args) => commands::review::run_guardrails(args, global),
        Commands::Iac { command } => commands::iac::run_iac(command, global),
        Commands::Sync { command } => commands::iac::run_sync(command, global),
        Commands::Proposals { command } => commands::proposals::run_proposals(command, global),
        Commands::Init(a) => authoring(AuthoringCommand::Init(a)),
        Commands::Docs { command } => commands::docs::run_docs(command, global),
        Commands::Doctor(args) => commands::ops::run_doctor(args, global),
        Commands::McpConfig(args) => commands::ops::run_mcp_config(args, global),
        Commands::Completions { shell } => commands::ops::run_completions(shell, Cli::command()),
        Commands::Open(args) => commands::docs::run_open(args, global),
        Commands::Policy { command } => commands::config::run_policy(command, global),
        Commands::Setup(args) => commands::ops::run_setup(args, global, tokio_rt),
        Commands::Update(args) => run_update(args, global, tokio_rt),
        Commands::CiCheck(args) => run_ci_check(args, global),
        Commands::Mcp(args) => run_mcp_multicall(args, global),
        Commands::Serve(args) => run_serve_multicall(args, global),
        Commands::VisionScore(args) => commands::ai::run_vision_score(args, global),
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

fn color_disabled_by_env(raw_json_errors: bool) -> bool {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return true;
    }
    if std::env::var_os("CLICOLOR").is_some_and(|v| v == "0") {
        return true;
    }
    raw_json_errors || (!std::io::stdout().is_terminal() && !std::io::stderr().is_terminal())
}

fn emit_cli_failure(failure: &CliFailure, json_errors: bool) {
    if json_errors {
        eprintln!("{}", failure.to_json_envelope_line());
    } else {
        eprintln!("error: {}", redact_chat_text(&failure.message));
        if let Some(hint) = failure.hint.as_deref().filter(|s| !s.trim().is_empty()) {
            eprintln!("hint: {}", redact_chat_text(hint));
        }
        if let Some(next) = failure
            .next_command
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            eprintln!("next: {}", redact_chat_text(next));
        }
    }
}

fn main() -> ExitCode {
    let raw_json_errors = wants_json_errors_from_args(std::env::args_os());
    let _no_color = color_disabled_by_env(raw_json_errors);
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
    fn help_command_groups_covers_all_visible_subcommands() {
        use std::collections::BTreeSet;

        let cmd = Cli::command();
        let visible_subcommands: BTreeSet<&str> = cmd
            .get_subcommands()
            .filter(|sub| !sub.is_hide_set() && sub.get_name() != "help")
            .map(clap::Command::get_name)
            .collect();

        let mut listed_vec = Vec::new();
        for line in HELP_COMMAND_GROUPS.lines().skip(1) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parts = trimmed.split_once("  ");
            assert!(
                parts.is_some(),
                "unexpected HELP_COMMAND_GROUPS row format: {line}"
            );
            let Some((_group, cmds)) = parts else {
                continue;
            };
            for item in cmds.split(',') {
                let name = item.trim();
                if !name.is_empty() {
                    listed_vec.push(name);
                }
            }
        }

        let mut listed_set = BTreeSet::new();
        for name in &listed_vec {
            assert!(
                listed_set.insert(*name),
                "duplicate subcommand '{name}' in HELP_COMMAND_GROUPS"
            );
        }

        let missing_from_help: Vec<&str> = visible_subcommands
            .difference(&listed_set)
            .copied()
            .collect();
        let extra_in_help: Vec<&str> = listed_set
            .difference(&visible_subcommands)
            .copied()
            .collect();
        assert!(
            missing_from_help.is_empty() && extra_in_help.is_empty(),
            "HELP_COMMAND_GROUPS parity mismatch: missing_from_help={missing_from_help:?}, extra_in_help={extra_in_help:?}"
        );
        assert!(
            !listed_set.contains("vision-score"),
            "hidden subcommand 'vision-score' must not appear in HELP_COMMAND_GROUPS"
        );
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

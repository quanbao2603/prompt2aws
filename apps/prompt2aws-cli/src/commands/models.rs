//! `models` (`list`, `add`, `update`, `test`, `delete`) CLI subcommands (`CLI-3`, `Wave U8`).

use clap::{Args, Subcommand, ValueEnum};
use p2a_application::{is_supported_model_protocol, ProbeModelRequest, SaveModelProfileRequest};
use p2a_ports::{CancellationCheck, SessionModelProfile};

use super::models_update::run_update;
pub use super::models_update::UpdateModelArgs;
use crate::commands::input::read_bounded_secret;
use crate::commands::output::confirm_or_require_yes;
use crate::commands::progress::run_cancellable_async;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliRuntimeOptions};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ReasoningEffortArg {
    Auto,
    None,
    Low,
    Medium,
    High,
}

impl ReasoningEffortArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::None => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum ModelsCommands {
    /// List configured model profiles (metadata only; never outputs secrets).
    List {
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Save or update a persistent custom model profile (never accepts --api-key on CLI).
    Add(AddModelArgs),
    /// Partially update an existing persistent custom model profile (`--clear-*` resets fields/keys).
    Update(UpdateModelArgs),
    /// Run a bounded network connectivity probe for a saved model profile.
    Test(TestModelArgs),
    /// Delete a saved model profile and wipe any associated stored secret.
    Delete(DeleteModelArgs),
}

#[derive(Debug, Args)]
pub struct AddModelArgs {
    /// Protocol (`openai | gemini | bedrock | ollama | openai_compatible | anthropic_compatible`).
    #[arg(long)]
    pub protocol: String,
    /// Model identifier (e.g. `gpt-4o-mini`, `llama3.2`).
    #[arg(long)]
    pub model: String,
    /// Optional explicit profile ID.
    #[arg(long)]
    pub id: Option<String>,
    /// Optional provider preset label.
    #[arg(long, default_value = "")]
    pub preset: String,
    /// Optional custom endpoint URL (validated against SSRF policy).
    #[arg(long)]
    pub base_url: Option<String>,
    /// Optional reasoning effort (`auto | none | low | medium | high`).
    #[arg(long, value_enum)]
    pub reasoning_effort: Option<ReasoningEffortArg>,
    /// Optional maximum output token budget (`512..=65536`).
    #[arg(long, value_parser = clap::value_parser!(u32).range(512..=65536))]
    pub max_output_tokens: Option<u32>,
    /// Prompt for masked API key (or read single bounded line from piped stdin).
    #[arg(long)]
    pub with_api_key: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct TestModelArgs {
    /// Saved model profile ID.
    pub profile_id: String,
    /// Optional cooperative deadline in milliseconds.
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct DeleteModelArgs {
    /// Saved model profile ID.
    pub profile_id: String,
    /// Confirm deletion without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

fn sanitize_url_for_display(raw: Option<&str>) -> Option<String> {
    raw.map(|u| {
        let without_frag = u.split('#').next().unwrap_or(u);
        let without_query = without_frag.split('?').next().unwrap_or(without_frag);
        if let Some((scheme, rest)) = without_query.split_once("://") {
            let clean_rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
            format!("{scheme}://{clean_rest}")
        } else {
            without_query.to_string()
        }
    })
}

pub(super) fn profile_json_view(p: &SessionModelProfile) -> serde_json::Value {
    serde_json::json!({
        "id": p.id,
        "provider_preset": p.provider_preset,
        "protocol": p.protocol,
        "model_id": p.model_id,
        "base_url": sanitize_url_for_display(p.base_url.as_deref()),
        "has_api_key": p.has_api_key,
        "storage_mode": p.storage_mode,
        "reasoning_effort": p.reasoning_effort,
        "max_output_tokens": p.max_output_tokens,
    })
}

pub(super) fn read_optional_api_key(with_api_key: bool) -> Result<Option<String>, CliFailure> {
    if !with_api_key {
        return Ok(None);
    }
    let secret = read_bounded_secret("Enter model profile API key (input hidden): ")?;
    let trimmed = secret.trim().to_string();
    if trimmed.is_empty() {
        return Err(CliFailure::runtime("API key must not be empty"));
    }
    Ok(Some(trimmed))
}

pub fn run_models(
    cmd: ModelsCommands,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    match cmd {
        ModelsCommands::List { json } => {
            let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
            let profiles = match ro.db_state() {
                CliDbState::Ready { .. } | CliDbState::InMemory => ro
                    .services
                    .models
                    .list_profiles()
                    .map_err(|err| CliFailure::from_application_error(&err))?,
                CliDbState::NotInitialized => Vec::new(),
                CliDbState::MigrationRequired { current, expected } => {
                    return Err(CliFailure::runtime(format!(
                        "database schema v{current} requires migration to v{expected}"
                    )));
                }
                CliDbState::FutureMigration { current, expected } => {
                    return Err(CliFailure::runtime(format!(
                        "database schema v{current} is newer than supported v{expected}"
                    )));
                }
            };
            let safe: Vec<_> = profiles.iter().map(profile_json_view).collect();
            if json {
                let pretty = serde_json::to_string_pretty(&serde_json::json!({
                    "profiles": safe,
                    "count": safe.len(),
                }))
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else if profiles.is_empty() {
                println!("No model profiles configured.");
            } else {
                for p in &profiles {
                    println!(
                        "{} | protocol={} | model={} | key={} | reasoning={} | max_tokens={} | url={}",
                        p.id,
                        p.protocol,
                        p.model_id,
                        if p.has_api_key { "set" } else { "none" },
                        p.reasoning_effort.map_or("auto", |e| e.as_str()),
                        p.max_output_tokens
                            .map_or_else(|| "-".to_string(), |n| n.to_string()),
                        sanitize_url_for_display(p.base_url.as_deref())
                            .unwrap_or_else(|| "-".to_string())
                    );
                }
            }
            Ok(())
        }
        ModelsCommands::Add(args) => {
            let proto = args.protocol.trim().to_ascii_lowercase();
            if !is_supported_model_protocol(&proto) {
                return Err(CliFailure::runtime(format!(
                    "unsupported model protocol '{}'",
                    args.protocol
                )));
            }
            let api_key = read_optional_api_key(args.with_api_key)?;
            let now = unix_now_secs();
            let runtime =
                composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
            let (saved, _) = runtime
                .services
                .models
                .save_profile(
                    SaveModelProfileRequest {
                        id: args.id,
                        provider_preset: args.preset,
                        protocol: proto,
                        model_id: args.model,
                        api_key,
                        clear_api_key: false,
                        base_url: args.base_url,
                        reasoning_effort: args.reasoning_effort.map(|e| e.as_str().to_string()),
                        max_output_tokens: args.max_output_tokens,
                    },
                    now.saturating_mul(1000),
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;

            let out = profile_json_view(&saved);
            if args.json {
                let pretty = serde_json::to_string_pretty(&out)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "Saved model profile '{}' (protocol={}, model={}).",
                    saved.id, saved.protocol, saved.model_id
                );
            }
            Ok(())
        }
        ModelsCommands::Update(args) => run_update(args, global),
        ModelsCommands::Test(args) => {
            let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
            if !ro.is_db_ready() {
                return Err(CliFailure::runtime(format!(
                    "model profile '{}' not found (workspace database not initialized)",
                    args.profile_id
                )));
            }
            let profile = ro
                .services
                .models
                .get_profile(&args.profile_id)
                .map_err(|err| CliFailure::from_application_error(&err))?
                .ok_or_else(|| {
                    CliFailure::runtime(format!("model profile '{}' not found", args.profile_id))
                })?;

            let (probe, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
                let models = &ro.services.models;
                let pid = args.profile_id.clone();
                let proto = profile.protocol.clone();
                async move {
                    let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
                    models
                        .probe_provider(
                            ProbeModelRequest {
                                profile_id: Some(pid),
                                protocol_or_provider: proto,
                                ..Default::default()
                            },
                            cancel_ref,
                        )
                        .await
                }
            })?;

            if args.json {
                let pretty = serde_json::to_string_pretty(&probe)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "Probe {} ({}): ok={} latency={}ms | {}",
                    args.profile_id, probe.provider, probe.ok, probe.latency_ms, probe.message
                );
            }
            if !probe.ok {
                return Err(CliFailure::runtime(format!(
                    "model profile probe failed: {}",
                    probe.message
                )));
            }
            Ok(())
        }
        ModelsCommands::Delete(args) => {
            let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
            if !ro.is_db_ready() {
                return Err(CliFailure::runtime(format!(
                    "model profile '{}' not found",
                    args.profile_id
                )));
            }
            let found = ro
                .services
                .models
                .get_profile(&args.profile_id)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if found.is_none() {
                return Err(CliFailure::runtime(format!(
                    "model profile '{}' not found",
                    args.profile_id
                )));
            }
            confirm_or_require_yes(
                args.yes,
                &format!(
                    "Delete model profile '{}' and wipe its stored secret?",
                    args.profile_id
                ),
            )?;
            let _now = unix_now_secs();
            let runtime =
                composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
            let remaining = runtime
                .services
                .models
                .delete_profile(&args.profile_id)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if args.json {
                let pretty = serde_json::to_string_pretty(&serde_json::json!({
                    "deleted": true,
                    "profile_id": args.profile_id,
                    "remaining_count": remaining.len(),
                }))
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!("Deleted model profile '{}'.", args.profile_id);
            }
            Ok(())
        }
    }
}

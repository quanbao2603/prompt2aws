//! `models update` CLI subcommand (`C1-1`, Wave U8 DB `v8` reasoning controls & secret wipe).

use clap::Args;
use p2a_application::{is_supported_model_protocol, SaveModelProfileRequest};

use super::models::{profile_json_view, read_optional_api_key, ReasoningEffortArg};
use crate::commands::output::confirm_or_require_yes;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliRuntimeOptions};

#[derive(Debug, Args)]
pub struct UpdateModelArgs {
    /// Saved model profile ID to update.
    pub profile_id: String,
    /// Optional updated protocol (`openai | gemini | bedrock | ollama | openai_compatible | anthropic_compatible`).
    #[arg(long)]
    pub protocol: Option<String>,
    /// Optional updated model identifier.
    #[arg(long)]
    pub model: Option<String>,
    /// Optional updated provider preset label.
    #[arg(long)]
    pub preset: Option<String>,
    /// Optional updated custom endpoint URL (validated against SSRF policy).
    #[arg(long, conflicts_with = "clear_base_url")]
    pub base_url: Option<String>,
    /// Clear any previously saved custom base URL.
    #[arg(long, conflicts_with = "base_url")]
    pub clear_base_url: bool,
    /// Optional updated reasoning effort (`auto | none | low | medium | high`).
    #[arg(long, value_enum, conflicts_with = "clear_reasoning_effort")]
    pub reasoning_effort: Option<ReasoningEffortArg>,
    /// Clear saved reasoning effort back to unset/auto.
    #[arg(long, conflicts_with = "reasoning_effort")]
    pub clear_reasoning_effort: bool,
    /// Optional updated max output tokens (`512..=65536`).
    #[arg(
        long,
        value_parser = clap::value_parser!(u32).range(512..=65536),
        conflicts_with = "clear_max_output_tokens"
    )]
    pub max_output_tokens: Option<u32>,
    /// Clear saved max output tokens back to unset/default.
    #[arg(long, conflicts_with = "max_output_tokens")]
    pub clear_max_output_tokens: bool,
    /// Prompt for masked replacement API key (or read single bounded line from piped stdin).
    #[arg(long, conflicts_with = "clear_api_key")]
    pub with_api_key: bool,
    /// Wipe the stored API key for this profile (requires TTY confirmation or `--yes`).
    #[arg(long, conflicts_with = "with_api_key")]
    pub clear_api_key: bool,
    /// Confirm clearing the stored API key without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

pub(super) fn run_update(args: UpdateModelArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let protocol_override = match args.protocol {
        Some(raw) => {
            let normalized = raw.trim().to_ascii_lowercase();
            if !is_supported_model_protocol(&normalized) {
                return Err(CliFailure::runtime(format!(
                    "unsupported model protocol '{raw}'"
                )));
            }
            Some(normalized)
        }
        None => None,
    };

    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    match ro.db_state() {
        CliDbState::Ready { .. } | CliDbState::InMemory => {}
        CliDbState::NotInitialized => {
            return Err(CliFailure::runtime(format!(
                "model profile '{}' not found (workspace database not initialized)",
                args.profile_id
            )));
        }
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
    }

    let existing = ro
        .services
        .models
        .get_profile(&args.profile_id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| {
            CliFailure::runtime(format!("model profile '{}' not found", args.profile_id))
        })?;

    if args.clear_api_key {
        confirm_or_require_yes(
            args.yes,
            &format!(
                "Clear stored API key for model profile '{}'?",
                args.profile_id
            ),
        )?;
    }

    let api_key = read_optional_api_key(args.with_api_key)?;
    let protocol = protocol_override.unwrap_or(existing.protocol);
    let model_id = args.model.unwrap_or(existing.model_id);
    let provider_preset = args.preset.unwrap_or(existing.provider_preset);
    let base_url = if args.clear_base_url {
        None
    } else {
        args.base_url.or(existing.base_url)
    };
    let reasoning_effort = if args.clear_reasoning_effort {
        None
    } else {
        match args.reasoning_effort {
            Some(effort) => Some(effort.as_str().to_string()),
            None => existing.reasoning_effort.map(|e| e.as_str().to_string()),
        }
    };
    let max_output_tokens = if args.clear_max_output_tokens {
        None
    } else {
        args.max_output_tokens.or(existing.max_output_tokens)
    };

    let now = unix_now_secs();
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let (saved, _) = runtime
        .services
        .models
        .save_profile(
            SaveModelProfileRequest {
                id: Some(existing.id),
                provider_preset,
                protocol,
                model_id,
                api_key,
                clear_api_key: args.clear_api_key,
                base_url,
                reasoning_effort,
                max_output_tokens,
            },
            now.saturating_mul(1000),
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        let pretty = serde_json::to_string_pretty(&profile_json_view(&saved))
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Updated model profile '{}' (protocol={}, model={}).",
            saved.id, saved.protocol, saved.model_id
        );
    }
    Ok(())
}

//! `--prompt-file`, `--spec-mode`, Ctrl-C/deadline cancellation, and long-spec JSON report
//! helpers for `prompt2aws generate` (`Wave B7-3`).

use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use p2a_ai::{MAX_INPUT_BYTES, MAX_INPUT_CHARS};
use p2a_application::{
    summarize_prompt_for_chat, AiProposalPreview, LongSpecMode, ResolveAiProviderRequest,
    ResolvedAiProvider,
};

use crate::commands::input::{read_bounded_stdin_bytes, read_safe_prompt_file};
use crate::commands::CliFailure;
use crate::composition::CliRuntime;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum AiProviderArg {
    Openai,
    #[value(alias = "openai_compatible")]
    OpenaiCompatible,
    #[value(alias = "anthropic_compatible")]
    AnthropicCompatible,
    Gemini,
    Ollama,
    Bedrock,
    Mock,
}

impl AiProviderArg {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::OpenaiCompatible => "openai_compatible",
            Self::AnthropicCompatible => "anthropic_compatible",
            Self::Gemini => "gemini",
            Self::Ollama => "ollama",
            Self::Bedrock => "bedrock",
            Self::Mock => "mock",
        }
    }
}

#[derive(Debug, Args)]
pub struct CommonAiArgs {
    /// Saved model profile ID from workspace SQLite / keyring.
    #[arg(long)]
    pub profile: Option<String>,
    /// AI provider adapter to invoke (defaults to `mock` when `--profile` is omitted).
    #[arg(long, value_enum)]
    pub provider: Option<AiProviderArg>,
    /// Optional provider model override.
    #[arg(long)]
    pub model: Option<String>,
    /// Optional local Ollama endpoint override (loopback only).
    #[arg(long)]
    pub ollama_endpoint: Option<String>,
    /// Optional custom base URL for openai-compatible or anthropic-compatible providers.
    #[arg(long)]
    pub base_url: Option<String>,
    /// Optional architecture diagram image attachment (.png, .jpg, .jpeg, .webp, <= 4 MiB).
    #[arg(long)]
    pub image: Option<PathBuf>,
    /// Maximum bounded self-healing rounds (1..=5).
    #[arg(long, default_value_t = 3)]
    pub max_heal: u8,
    /// Explicitly approve committing the validated proposal without interactive prompt.
    #[arg(long)]
    pub yes: bool,
    /// Preview diff, validation, and layout only without committing or writing files.
    #[arg(long)]
    pub dry_run: bool,
    /// Emit machine-readable JSON summary to stdout.
    #[arg(long = "json-report", visible_alias = "json")]
    pub json_report: bool,
}

pub(crate) fn resolve_provider_opts(
    runtime: &CliRuntime,
    profile: Option<String>,
    provider: Option<AiProviderArg>,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    base_url: Option<String>,
) -> Result<ResolvedAiProvider, CliFailure> {
    if profile.is_some() && provider.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --profile with --provider override; pass --profile or --provider",
        ));
    }
    let provider_str = if profile.is_some() {
        None
    } else {
        Some(provider.unwrap_or(AiProviderArg::Mock).as_str().to_string())
    };
    runtime
        .services
        .models
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: profile,
            provider: provider_str,
            model,
            ollama_endpoint,
            custom_base_url: base_url,
            aws_region: None,
        })
        .map_err(|err| CliFailure::from_application_error(&err))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum SpecModeArg {
    #[default]
    Auto,
    Standard,
    SinglePage,
    MultiPage,
}

impl SpecModeArg {
    pub fn into_mode(self) -> LongSpecMode {
        match self {
            Self::Auto => LongSpecMode::Auto,
            Self::Standard => LongSpecMode::Standard,
            Self::SinglePage => LongSpecMode::SinglePage,
            Self::MultiPage => LongSpecMode::MultiPage,
        }
    }
}

pub(crate) struct ResolvedCliPrompt {
    pub text: String,
    pub source_digest: String,
}

fn is_distill_json_envelope(raw: &str) -> bool {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return false;
    }
    matches!(
        serde_json::from_str::<serde_json::Value>(trimmed),
        Ok(serde_json::Value::Object(map))
            if map.contains_key("brief_markdown")
                && map.contains_key("provider_id")
                && map.contains_key("mode")
    )
}

pub(crate) fn resolve_cli_prompt(
    inline: Option<String>,
    prompt_file: Option<&Path>,
) -> Result<ResolvedCliPrompt, CliFailure> {
    match (inline, prompt_file) {
        (Some(_), Some(_)) => Err(CliFailure::validation(
            "cannot supply both inline <PROMPT> and --prompt-file; pass only one",
        )),
        (None, None) => Err(CliFailure::validation(
            "either <PROMPT> or --prompt-file <PATH> is required",
        )),
        (Some(text), None) => {
            enforce_prompt_limits(&text)?;
            let digest = summarize_prompt_for_chat(&text).prompt_source_digest;
            Ok(ResolvedCliPrompt {
                text,
                source_digest: digest,
            })
        }
        (None, Some(path)) => {
            let text = if path == Path::new("-") {
                let bytes = read_bounded_stdin_bytes(MAX_INPUT_BYTES, "prompt")?;
                let decoded = String::from_utf8(bytes)
                    .map_err(|_| CliFailure::validation("prompt from stdin must be valid UTF-8"))?;
                if is_distill_json_envelope(&decoded) {
                    return Err(CliFailure::validation(
                        "cannot pipe `distill --json` output into `--prompt-file -`; rerun `distill` without `--json` to pipe Markdown",
                    ));
                }
                decoded
            } else {
                read_safe_prompt_file(path)?
            };
            enforce_prompt_limits(&text)?;
            let digest = summarize_prompt_for_chat(&text).prompt_source_digest;
            Ok(ResolvedCliPrompt {
                text,
                source_digest: digest,
            })
        }
    }
}

fn enforce_prompt_limits(text: &str) -> Result<(), CliFailure> {
    if text.trim().is_empty() {
        return Err(CliFailure::validation("prompt must not be empty"));
    }
    if text.len() > MAX_INPUT_BYTES {
        return Err(CliFailure::validation(format!(
            "prompt exceeds maximum {MAX_INPUT_BYTES} bytes"
        )));
    }
    if text.chars().count() > MAX_INPUT_CHARS {
        return Err(CliFailure::validation(format!(
            "prompt exceeds maximum {MAX_INPUT_CHARS} characters"
        )));
    }
    Ok(())
}

pub(super) fn attach_long_spec_report_fields(
    report: &mut serde_json::Value,
    preview: &AiProposalPreview,
    source_digest: Option<&str>,
) {
    if let Some(digest) = preview
        .long_spec_provenance
        .as_ref()
        .map(|p| p.source_digest.as_str())
        .or(source_digest)
    {
        report["source_digest"] = serde_json::json!(digest);
    }
    if let Some(ref bp) = preview.blueprint {
        report["blueprint"] = serde_json::json!(bp);
    }
    if let Some(ref cov) = preview.coverage_report {
        report["coverage_report"] = serde_json::json!(cov);
    }
    if let Some(ref lsp) = preview.long_spec_provenance {
        report["long_spec_provenance"] = serde_json::json!(lsp);
    }
    if !preview.page_layouts.is_empty() {
        report["page_layouts_count"] = serde_json::json!(preview.page_layouts.len());
    }
}

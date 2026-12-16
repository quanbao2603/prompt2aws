//! `--prompt-file`, `--spec-mode`, Ctrl-C/deadline cancellation, and long-spec JSON report
//! helpers for `prompt2aws generate` (`Wave B7-3`).

use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use p2a_ai::{MAX_INPUT_BYTES, MAX_INPUT_CHARS};
use p2a_application::{
    summarize_prompt_for_chat, AiProposalPreview, LongSpecMode, ResolveAiProviderRequest,
    ResolvedAiProvider,
};
use p2a_ports::ReasoningEffort;

use crate::commands::cli_config::load_effective_cli_defaults;
use crate::commands::input::{read_bounded_stdin_bytes, read_safe_prompt_file};
use crate::commands::models::ReasoningEffortArg;
use crate::commands::models_global::{
    find_global_profile, load_global_profiles, merge_workspace_and_global_profiles,
};
use crate::commands::CliFailure;
use crate::composition::{CliDbState, CliWorkspaceReadAccess};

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
    /// AI provider adapter (`openai`, `gemini`, `bedrock`, `ollama`, `openai_compatible`, `anthropic_compatible`, `mock`).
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
    /// Optional AWS region override (used by Bedrock / cli-config default).
    #[arg(long)]
    pub region: Option<String>,
    /// Optional reasoning effort (`auto | none | low | medium | high`).
    #[arg(long, value_enum)]
    pub reasoning_effort: Option<ReasoningEffortArg>,
    /// Optional maximum output token budget (`512..=65536`).
    #[arg(long, value_parser = clap::value_parser!(u32).range(512..=65536))]
    pub max_output_tokens: Option<u32>,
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

fn find_sole_ready_provider<R: CliWorkspaceReadAccess>(
    runtime: &R,
) -> (Option<String>, Option<String>) {
    let ws_profiles = if matches!(
        runtime.db_state(),
        CliDbState::Ready { .. } | CliDbState::InMemory
    ) {
        runtime
            .workspace_read_services()
            .list_model_profiles()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let global_profiles = load_global_profiles().unwrap_or_default();
    let merged = merge_workspace_and_global_profiles(ws_profiles, global_profiles);
    if merged.len() == 1 {
        return (Some(merged[0].profile.id.clone()), None);
    }
    if merged.len() > 1 {
        return (None, None);
    }
    let byok = runtime.workspace_read_services().byok_status();
    let p = &byok.providers;
    let ready: Vec<&'static str> = [
        "openai",
        "gemini",
        "bedrock",
        "openai_compatible",
        "anthropic_compatible",
    ]
    .into_iter()
    .filter(|name| p.is_ready(name))
    .collect();
    if ready.len() == 1 {
        return (None, Some(ready[0].to_string()));
    }
    (None, None)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CliProviderResolveRequest {
    pub profile: Option<String>,
    pub provider: Option<AiProviderArg>,
    pub model: Option<String>,
    pub ollama_endpoint: Option<String>,
    pub base_url: Option<String>,
    pub region: Option<String>,
}

impl From<&CommonAiArgs> for CliProviderResolveRequest {
    fn from(common: &CommonAiArgs) -> Self {
        Self {
            profile: common.profile.clone(),
            provider: common.provider,
            model: common.model.clone(),
            ollama_endpoint: common.ollama_endpoint.clone(),
            base_url: common.base_url.clone(),
            region: common.region.clone(),
        }
    }
}

pub(crate) fn resolve_provider_opts<R: CliWorkspaceReadAccess>(
    runtime: &R,
    req: CliProviderResolveRequest,
) -> Result<ResolvedAiProvider, CliFailure> {
    if req.profile.is_some() && req.provider.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --profile with --provider override; pass --profile or --provider",
        ));
    }
    let defaults = load_effective_cli_defaults(runtime)?;
    let aws_region = req.region.or(defaults.default_region);

    let (resolved_profile, resolved_provider) = if let Some(pid) = req.profile {
        (Some(pid), None)
    } else if let Some(prov) = req.provider {
        (None, Some(prov.as_str().to_string()))
    } else if let Some(def_prof) = defaults.default_profile {
        (Some(def_prof), None)
    } else if let Some(def_prov) = defaults.default_provider {
        (None, Some(def_prov))
    } else {
        let (sole_prof, sole_prov) = find_sole_ready_provider(runtime);
        if sole_prof.is_none() && sole_prov.is_none() {
            return Err(CliFailure::runtime(
                "AI_PROVIDER_NOT_CONFIGURED: no AI provider or default model profile is configured (refusing silent mock fallback)",
            )
            .with_error_code("AI_PROVIDER_NOT_CONFIGURED")
            .with_hint(
                "Pass --provider <openai|gemini|bedrock|ollama|mock> or --profile <ID>, or run 'prompt2aws models set-default <ID>'",
            )
            .with_next_command("prompt2aws models set-default <ID>"));
        }
        (sole_prof, sole_prov)
    };

    if let Some(pid) = resolved_profile {
        let in_workspace = if matches!(
            runtime.db_state(),
            CliDbState::Ready { .. } | CliDbState::InMemory
        ) {
            runtime
                .workspace_read_services()
                .get_model_profile(&pid)
                .map_err(|err| CliFailure::from_application_error(&err))?
                .is_some()
        } else {
            false
        };
        if in_workspace {
            return runtime
                .workspace_read_services()
                .resolve_provider_for_request(ResolveAiProviderRequest {
                    model_profile_id: Some(pid),
                    provider: None,
                    model: req.model,
                    ollama_endpoint: req.ollama_endpoint,
                    custom_base_url: req.base_url,
                    aws_region,
                })
                .map_err(|err| CliFailure::from_application_error(&err));
        }
        if let Some(gp) = find_global_profile(&pid)? {
            let effective_model = req
                .model
                .filter(|m| !m.trim().is_empty())
                .or(Some(gp.model_id));
            let (eff_ollama, eff_base_url) = if gp.protocol == "ollama" {
                (req.ollama_endpoint.or(gp.base_url), req.base_url)
            } else {
                (req.ollama_endpoint, req.base_url.or(gp.base_url))
            };
            let mut resolved = runtime
                .workspace_read_services()
                .resolve_provider_for_request(ResolveAiProviderRequest {
                    model_profile_id: None,
                    provider: Some(gp.protocol),
                    model: effective_model,
                    ollama_endpoint: eff_ollama,
                    custom_base_url: eff_base_url,
                    aws_region,
                })
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if let Some(effort) = gp.reasoning_effort.filter(|e| *e != ReasoningEffort::Auto) {
                resolved.reasoning_effort = Some(effort);
            }
            if resolved.max_output_tokens.is_none() {
                resolved.max_output_tokens = gp.max_output_tokens;
            }
            return Ok(resolved);
        }
        return Err(CliFailure::runtime(format!(
            "model profile '{pid}' not found in workspace or global profiles"
        ))
        .with_error_code("MODEL_NOT_FOUND")
        .with_next_command("prompt2aws models list"));
    }

    runtime
        .workspace_read_services()
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: None,
            provider: resolved_provider,
            model: req.model,
            ollama_endpoint: req.ollama_endpoint,
            custom_base_url: req.base_url,
            aws_region,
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

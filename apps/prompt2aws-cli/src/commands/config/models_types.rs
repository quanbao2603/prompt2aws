//! Shared model profile arg/enum types and JSON/key helpers for `models`, `models_update`, and `models_global`.

use clap::{Args, ValueEnum};
use p2a_ports::SessionModelProfile;

use crate::commands::input::read_bounded_secret;
use crate::commands::CliFailure;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ModelProtocolArg {
    Openai,
    Gemini,
    Bedrock,
    Ollama,
    #[value(name = "openai_compatible", alias = "openai-compatible")]
    OpenaiCompatible,
    #[value(name = "anthropic_compatible", alias = "anthropic-compatible")]
    AnthropicCompatible,
}

impl ModelProtocolArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Gemini => "gemini",
            Self::Bedrock => "bedrock",
            Self::Ollama => "ollama",
            Self::OpenaiCompatible => "openai_compatible",
            Self::AnthropicCompatible => "anthropic_compatible",
        }
    }
}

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

#[derive(Debug, Args)]
pub struct AddModelArgs {
    #[arg(long, value_enum)]
    pub protocol: ModelProtocolArg,
    #[arg(long)]
    pub model: String,
    #[arg(long)]
    pub id: Option<String>,
    #[arg(long, default_value = "")]
    pub preset: String,
    #[arg(long)]
    pub base_url: Option<String>,
    #[arg(long, value_enum)]
    pub reasoning_effort: Option<ReasoningEffortArg>,
    #[arg(
        long,
        value_parser = clap::value_parser!(u32).range(512..=65536)
    )]
    pub max_output_tokens: Option<u32>,
    #[arg(long)]
    pub with_api_key: bool,
    #[arg(long)]
    pub global: bool,
    #[arg(long)]
    pub json: bool,
}

pub(crate) fn sanitize_url_for_display(raw: Option<&str>) -> Option<String> {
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

pub(crate) fn profile_json_view(p: &SessionModelProfile) -> serde_json::Value {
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

pub(crate) fn read_optional_api_key(with_api_key: bool) -> Result<Option<String>, CliFailure> {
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

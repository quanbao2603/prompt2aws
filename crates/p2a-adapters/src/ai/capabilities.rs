//! Shared AI multimodal normalization, model capability inference, and OpenAI response parser helpers (`S1-3`).

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, PortError, PortErrorCategory,
    ReasoningEffort, TokenUsage,
};
use serde_json::Value;

/// Validates and normalizes every `AiImageAttachment` in `request` before provider payload assembly.
pub(crate) fn normalize_request_images(request: &mut AiCompletionRequest) -> Result<(), PortError> {
    for img in &mut request.image_attachments {
        *img = img.normalized()?;
    }
    Ok(())
}

/// Returns the non-empty per-request model override or falls back to `default_model`.
pub(crate) fn effective_request_model<'a>(
    request: &'a AiCompletionRequest,
    default_model: &'a str,
) -> &'a str {
    request
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(default_model)
}

fn bare_lower_model(model: &str) -> String {
    model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase()
}

/// Returns `true` for DeepSeek models whose `json_object` constrained decoding
/// can degenerate into repeated whitespace loops (`\r\n\n `) until `max_tokens`.
pub(crate) fn model_avoids_json_object_mode(model: &str) -> bool {
    model.to_ascii_lowercase().contains("deepseek")
}

/// Returns `true` for OpenAI reasoning / newer model families (`o1`, `o3`, `o4-mini`, `gpt-5*`)
/// that forbid `temperature` and expect `max_completion_tokens` instead of `max_tokens`.
pub fn is_reasoning_model_family(model: &str) -> bool {
    let bare = bare_lower_model(model);
    bare == "o1"
        || bare.starts_with("o1-")
        || bare == "o3"
        || bare.starts_with("o3-")
        || bare == "o4-mini"
        || bare.starts_with("o4-mini-")
        || bare == "gpt-5"
        || bare.starts_with("gpt-5-")
        || bare.starts_with("gpt-5.")
}

/// Returns `true` for OpenAI models that accept multimodal image_url inputs.
pub fn model_supports_openai_vision(model: &str) -> bool {
    let bare = bare_lower_model(model);
    if bare.starts_with("gpt-4o")
        || bare.starts_with("gpt-4.1")
        || bare.starts_with("gpt-4.5")
        || bare.starts_with("gpt-4-turbo")
        || bare.starts_with("gpt-4-vision")
        || bare.starts_with("gpt-5")
        || bare.starts_with("o4-mini")
    {
        return true;
    }
    if bare == "o1" || bare.starts_with("o1-20") {
        return true;
    }
    if bare == "o3" || bare.starts_with("o3-20") || bare.starts_with("o3-pro") {
        return true;
    }
    false
}

/// Returns `true` for Anthropic / Claude models that accept image content blocks.
pub fn model_supports_anthropic_vision(model: &str) -> bool {
    let bare = bare_lower_model(model);
    bare.starts_with("claude-3")
        || bare.starts_with("claude-sonnet-4")
        || bare.starts_with("claude-opus-4")
        || bare.starts_with("claude-haiku-4")
        || bare.starts_with("claude-4")
}

/// Returns `true` for Gemini models that accept `inlineData` image parts.
pub fn model_supports_gemini_vision(model: &str) -> bool {
    let bare = bare_lower_model(model);
    bare.starts_with("gemini-1.5")
        || bare.starts_with("gemini-2")
        || bare.starts_with("gemini-3")
        || bare.starts_with("gemini-pro-vision")
}

/// Returns `true` for Ollama local models with native vision support (not text-only `llama3.1:8b`).
pub fn model_supports_ollama_vision(model: &str) -> bool {
    let lower = bare_lower_model(model);
    if lower.is_empty() {
        return false;
    }
    let base = lower.split(':').next().unwrap_or(&lower);
    if lower.contains("vision")
        || base.starts_with("llava")
        || base.starts_with("bakllava")
        || base.starts_with("moondream")
        || base.starts_with("minicpm-v")
        || base.starts_with("pixtral")
        || base.starts_with("internvl")
        || base.contains("-vl")
        || base.contains("2.5vl")
        || base.contains("2vl")
        || base.contains("3vl")
        || base == "llama4"
        || base.starts_with("llama4-")
        || base.starts_with("mistral-small3.1")
        || base.starts_with("mistral-small3.2")
    {
        return true;
    }
    base == "gemma3" && !lower.starts_with("gemma3:1b")
}

/// Returns `true` for known multimodal models served over OpenAI-compatible gateways.
pub fn model_supports_openai_compatible_vision(model: &str) -> bool {
    let bare = bare_lower_model(model);
    model_supports_openai_vision(&bare)
        || model_supports_anthropic_vision(&bare)
        || model_supports_gemini_vision(&bare)
        || model_supports_ollama_vision(&bare)
        || bare.starts_with("grok-2-vision")
        || bare.starts_with("grok-vision")
        || bare.starts_with("glm-4v")
        || bare.starts_with("llama-3.2-11b-vision")
        || bare.starts_with("llama-3.2-90b-vision")
        || bare.starts_with("llama-4")
}

/// Returns `true` for AWS Bedrock Converse models supporting `image` content blocks.
pub fn model_supports_bedrock_vision(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let unprefixed = lower
        .strip_prefix("us.")
        .or_else(|| lower.strip_prefix("eu."))
        .or_else(|| lower.strip_prefix("ap."))
        .or_else(|| lower.strip_prefix("apac."))
        .or_else(|| lower.strip_prefix("global."))
        .unwrap_or(&lower);
    if let Some(rest) = unprefixed.strip_prefix("anthropic.") {
        return model_supports_anthropic_vision(rest);
    }
    unprefixed.starts_with("amazon.nova-lite")
        || unprefixed.starts_with("amazon.nova-pro")
        || unprefixed.starts_with("amazon.nova-premier")
        || unprefixed.starts_with("meta.llama3-2-11b")
        || unprefixed.starts_with("meta.llama3-2-90b")
        || unprefixed.starts_with("meta.llama4")
        || unprefixed.starts_with("mistral.pixtral")
}

pub fn build_tiny_probe_request(provider: &str, model: Option<String>) -> AiCompletionRequest {
    build_probe_request_with_effort(provider, model, None)
}

pub fn build_probe_request_with_effort(
    provider: &str,
    model: Option<String>,
    reasoning_effort: Option<ReasoningEffort>,
) -> AiCompletionRequest {
    let clean_model = model.filter(|m| !m.trim().is_empty());
    let explicit_effort = reasoning_effort.filter(|e| *e != ReasoningEffort::Auto);
    let effective_effort = if let Some(effort) = explicit_effort {
        Some(effort)
    } else if provider == "openai"
        || clean_model
            .as_deref()
            .is_some_and(is_reasoning_model_family)
    {
        Some(ReasoningEffort::Low)
    } else if provider == "openai_compatible" {
        clean_model
            .as_deref()
            .is_some_and(model_avoids_json_object_mode)
            .then_some(ReasoningEffort::None)
    } else {
        Some(ReasoningEffort::Low)
    };
    let max_output_tokens = match effective_effort {
        Some(ReasoningEffort::Medium | ReasoningEffort::High) => 2048,
        Some(ReasoningEffort::Low) if explicit_effort.is_some() => 1024,
        _ => 128,
    };
    AiCompletionRequest {
        request_id: format!("probe-{provider}"),
        model: clean_model,
        system_prompt: "Reply with OK.".to_string(),
        user_prompt: "ping".to_string(),
        max_output_tokens,
        temperature_tenths: 0,
        expect_json: false,
        image_attachments: Vec::new(),
        reasoning_effort: effective_effort,
    }
}

/// Pure wire response parser (unit-testable offline).
pub fn parse_openai_response_body(
    raw_json: &str,
    request_id: &str,
    fallback_model: &str,
) -> Result<AiCompletionResponse, PortError> {
    parse_openai_response_body_with_provider("openai", raw_json, request_id, fallback_model)
}

/// Shared wire response parser for OpenAI and OpenAI-compatible gateways.
pub fn parse_openai_response_body_with_provider(
    provider_id: &str,
    raw_json: &str,
    request_id: &str,
    fallback_model: &str,
) -> Result<AiCompletionResponse, PortError> {
    let val: Value = serde_json::from_str(raw_json).map_err(|err| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("{provider_id} returned malformed JSON: {err}"),
            false,
        )
    })?;
    let model_id = val
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or(fallback_model)
        .to_string();
    let usage = TokenUsage {
        input_tokens: val
            .get("usage")
            .and_then(|u| u.get("prompt_tokens"))
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok()),
        output_tokens: val
            .get("usage")
            .and_then(|u| u.get("completion_tokens"))
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok()),
        total_tokens: val
            .get("usage")
            .and_then(|u| u.get("total_tokens"))
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok()),
    };
    let first_choice = val
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first());
    let finish_reason = first_choice
        .and_then(|c| c.get("finish_reason"))
        .and_then(|v| v.as_str());
    let message = first_choice.and_then(|c| c.get("message"));
    let raw_content = message
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str());
    let content = match raw_content {
        Some(s) if !s.trim().is_empty() => s.to_string(),
        other_opt => {
            let has_reasoning = message
                .and_then(|m| m.get("reasoning_content").or_else(|| m.get("reasoning")))
                .and_then(|s| s.as_str())
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
            let fr = finish_reason.unwrap_or("unknown");
            let out_str = usage
                .output_tokens
                .map_or_else(|| "unknown".to_string(), |n| n.to_string());
            let err_msg = if has_reasoning && finish_reason == Some("length") {
                format!(
                    "{provider_id} model '{model_id}' exhausted max_tokens (output_tokens={out_str}, finish_reason=length) inside reasoning_content before emitting any message.content; lower reasoning_effort to none/low or raise max_output_tokens in Model Profile, or switch to a non-thinking chat model"
                )
            } else if has_reasoning {
                format!(
                    "{provider_id} model '{model_id}' returned empty message.content with non-empty reasoning_content (finish_reason={fr}, output_tokens={out_str}); lower reasoning_effort to none/low or raise max_output_tokens in Model Profile, or switch to a non-thinking chat model or check gateway response format"
                )
            } else if other_opt.is_some() {
                format!(
                    "{provider_id} model '{model_id}' returned empty message.content (finish_reason={fr}, output_tokens={out_str})"
                )
            } else {
                format!("{provider_id} response missing choices[0].message.content")
            };
            return Err(PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                err_msg,
                false,
            ));
        }
    };
    Ok(AiCompletionResponse {
        provider_id: provider_id.to_string(),
        model_id,
        request_id: request_id.to_string(),
        content,
        usage,
    })
}

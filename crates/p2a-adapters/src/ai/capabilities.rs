//! Shared AI multimodal normalization and model capability inference helpers (`S1-3`).

use p2a_ports::{AiCompletionRequest, PortError};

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

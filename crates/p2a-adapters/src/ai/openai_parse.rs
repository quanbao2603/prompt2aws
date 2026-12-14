//! Pure OpenAI Chat Completions wire response parser (`CORE-P0-3`).

use p2a_ports::{port_error_codes, AiCompletionResponse, PortError, PortErrorCategory, TokenUsage};
use serde_json::Value;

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

//! Pure Bedrock Converse model validation, request body builder, and response parser.

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, PortError, PortErrorCategory,
    TokenUsage,
};
use serde_json::Value;

pub const DEFAULT_BEDROCK_MODEL: &str = "anthropic.claude-3-7-sonnet-20250219-v1:0";
pub const BEDROCK_INVALID_MODEL_ERROR_CODE: &str = "AI_BEDROCK_INVALID_MODEL";

pub(super) fn bedrock_err(
    code: &'static str,
    cat: PortErrorCategory,
    msg: impl Into<String>,
    retryable: bool,
) -> PortError {
    PortError::new(code, cat, msg, retryable)
}

/// Validates a Bedrock model identifier against `[A-Za-z0-9._:-]+` without path traversal,
/// query/fragment delimiters, slashes, or whitespace.
pub fn validate_bedrock_model_id(model: &str) -> Result<&str, PortError> {
    let valid = !model.is_empty()
        && model != "."
        && model != ".."
        && !model.contains("..")
        && model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'));
    if !valid {
        return Err(bedrock_err(
            BEDROCK_INVALID_MODEL_ERROR_CODE,
            PortErrorCategory::PolicyDenied,
            "InvalidInput: Bedrock model identifier must match [A-Za-z0-9._:-]+ without path traversal",
            false,
        ));
    }
    Ok(model)
}

/// Pure wire request builder for AWS Bedrock Converse API (unit-testable offline).
/// Emits `image` blocks (`png | jpeg | webp`) before the text block when `image_attachments` is non-empty.
pub fn build_bedrock_converse_request_body(
    request: &AiCompletionRequest,
) -> Result<Value, PortError> {
    let mut content = Vec::with_capacity(request.image_attachments.len() + 1);
    for img in &request.image_attachments {
        let norm = img.normalized()?;
        let fmt = match norm.mime_type.as_str() {
            "image/png" => "png",
            "image/jpeg" => "jpeg",
            "image/webp" => "webp",
            other => {
                return Err(PortError::invalid_input(format!(
                    "unsupported Bedrock image mime_type '{other}'"
                )));
            }
        };
        content.push(serde_json::json!({
            "image": { "format": fmt, "source": { "bytes": norm.base64_data } }
        }));
    }
    content.push(serde_json::json!({ "text": request.user_prompt }));

    let mut body = serde_json::json!({
        "messages": [{ "role": "user", "content": content }],
        "inferenceConfig": {
            "maxTokens": request.max_output_tokens.max(1),
            "temperature": f64::from(request.temperature_tenths) / 10.0
        }
    });
    if !request.system_prompt.trim().is_empty() {
        body["system"] = serde_json::json!([{ "text": request.system_prompt }]);
    }
    Ok(body)
}

/// Pure wire response parser for AWS Bedrock Converse API (unit-testable offline).
pub fn parse_bedrock_converse_response_body(
    raw_json: &str,
    request_id: &str,
    model_id: &str,
) -> Result<AiCompletionResponse, PortError> {
    let val: Value = serde_json::from_str(raw_json).map_err(|err| {
        bedrock_err(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("bedrock returned malformed JSON: {err}"),
            false,
        )
    })?;
    let blocks = val
        .pointer("/output/message/content")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            bedrock_err(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                "bedrock response missing output.message.content array",
                false,
            )
        })?;
    let text_parts: Vec<&str> = blocks
        .iter()
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect();
    if text_parts.is_empty() {
        return Err(bedrock_err(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            "bedrock response missing text content block",
            false,
        ));
    }
    let usage_val = val.get("usage");
    let u32_field = |k: &str| {
        usage_val
            .and_then(|u| u.get(k))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let input_tokens = u32_field("inputTokens");
    let output_tokens = u32_field("outputTokens");
    let total_tokens = u32_field("totalTokens")
        .or_else(|| input_tokens.and_then(|i| output_tokens.map(|o| i.saturating_add(o))));
    Ok(AiCompletionResponse {
        provider_id: "bedrock".to_string(),
        model_id: model_id.to_string(),
        request_id: request_id.to_string(),
        content: text_parts.join(""),
        usage: TokenUsage {
            input_tokens,
            output_tokens,
            total_tokens,
        },
    })
}

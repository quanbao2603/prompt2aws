//! Pure, unit-testable SSE/NDJSON/EventStream delta accumulators (`CORE-P2-1`).

use p2a_ports::{
    port_error_codes, AiCompletionResponse, AiDeltaSink, PortError, PortErrorCategory, TokenUsage,
};
use serde_json::Value;

pub use crate::ai::streaming_parsers_ext::{GeminiStreamAccumulator, OllamaStreamAccumulator};

pub(crate) fn invalid_stream_err(provider_id: &str, msg: impl Into<String>) -> PortError {
    PortError::new(
        port_error_codes::INVALID_RESPONSE,
        PortErrorCategory::InvalidResponse,
        format!("{provider_id} stream error: {}", msg.into()),
        false,
    )
}

pub(crate) fn parse_sse_data_line(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return None;
    }
    trimmed
        .strip_prefix("data:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Accumulates OpenAI / OpenAI-compatible SSE `data: {...}` chunks into [`AiCompletionResponse`].
#[derive(Debug)]
pub struct OpenAiStreamAccumulator {
    provider_id: String,
    request_id: String,
    model_id: String,
    content: String,
    usage: TokenUsage,
    finish_reason: Option<String>,
    saw_reasoning: bool,
    done: bool,
}

impl OpenAiStreamAccumulator {
    pub fn new(provider_id: &str, request_id: &str, fallback_model: &str) -> Self {
        Self {
            provider_id: provider_id.to_string(),
            request_id: request_id.to_string(),
            model_id: fallback_model.to_string(),
            content: String::new(),
            usage: TokenUsage::default(),
            finish_reason: None,
            saw_reasoning: false,
            done: false,
        }
    }

    pub fn push_line(
        &mut self,
        line: &str,
        sink: Option<&dyn AiDeltaSink>,
    ) -> Result<(), PortError> {
        let Some(data) = parse_sse_data_line(line) else {
            return Ok(());
        };
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let val: Value = serde_json::from_str(data).map_err(|e| {
            invalid_stream_err(&self.provider_id, format!("malformed SSE JSON: {e}"))
        })?;
        if let Some(m) = val
            .get("model")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.model_id = m.to_string();
        }
        if let Some(u) = val.get("usage").filter(|v| !v.is_null()) {
            self.usage.input_tokens = u
                .get("prompt_tokens")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .or(self.usage.input_tokens);
            self.usage.output_tokens = u
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .or(self.usage.output_tokens);
            self.usage.total_tokens = u
                .get("total_tokens")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .or(self.usage.total_tokens);
        }
        if let Some(choice) = val
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        {
            if let Some(fr) = choice.get("finish_reason").and_then(Value::as_str) {
                self.finish_reason = Some(fr.to_string());
            }
            if let Some(delta) = choice.get("delta") {
                if delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
                {
                    self.saw_reasoning = true;
                }
                if let Some(chunk) = delta.get("content").and_then(Value::as_str) {
                    if !chunk.is_empty() {
                        self.content.push_str(chunk);
                        if let Some(s) = sink {
                            s.on_delta(chunk);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<AiCompletionResponse, PortError> {
        if self.content.trim().is_empty() {
            let fr = self.finish_reason.as_deref().unwrap_or("unknown");
            let msg = if self.saw_reasoning {
                format!(
                    "{} model '{}' streamed empty content with reasoning_content (finish_reason={fr})",
                    self.provider_id, self.model_id
                )
            } else {
                format!(
                    "{} model '{}' streamed empty content (finish_reason={fr})",
                    self.provider_id, self.model_id
                )
            };
            return Err(PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                msg,
                false,
            ));
        }
        Ok(AiCompletionResponse {
            provider_id: self.provider_id,
            model_id: self.model_id,
            request_id: self.request_id,
            content: self.content,
            usage: self.usage,
        })
    }
}

/// Accumulates Anthropic Messages API SSE events into [`AiCompletionResponse`].
#[derive(Debug)]
pub struct AnthropicStreamAccumulator {
    request_id: String,
    model_id: String,
    content: String,
    input_tokens: Option<u32>,
    output_tokens: Option<u32>,
    stop_reason: Option<String>,
}

impl AnthropicStreamAccumulator {
    pub fn new(request_id: &str, fallback_model: &str) -> Self {
        Self {
            request_id: request_id.to_string(),
            model_id: fallback_model.to_string(),
            content: String::new(),
            input_tokens: None,
            output_tokens: None,
            stop_reason: None,
        }
    }

    pub fn push_line(
        &mut self,
        line: &str,
        sink: Option<&dyn AiDeltaSink>,
    ) -> Result<(), PortError> {
        let Some(data) = parse_sse_data_line(line) else {
            return Ok(());
        };
        if data == "[DONE]" {
            return Ok(());
        }
        let val: Value = serde_json::from_str(data).map_err(|e| {
            invalid_stream_err("anthropic_compatible", format!("malformed SSE JSON: {e}"))
        })?;
        let ev_type = val.get("type").and_then(Value::as_str).unwrap_or_default();
        match ev_type {
            "message_start" => {
                if let Some(msg) = val.get("message") {
                    if let Some(m) = msg
                        .get("model")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        self.model_id = m.to_string();
                    }
                    if let Some(inp) = msg
                        .pointer("/usage/input_tokens")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok())
                    {
                        self.input_tokens = Some(inp);
                    }
                }
            }
            "content_block_delta" => {
                if let Some(delta) = val.get("delta") {
                    if delta.get("type").and_then(Value::as_str) == Some("text_delta") {
                        if let Some(txt) = delta.get("text").and_then(Value::as_str) {
                            if !txt.is_empty() {
                                self.content.push_str(txt);
                                if let Some(s) = sink {
                                    s.on_delta(txt);
                                }
                            }
                        }
                    }
                }
            }
            "message_delta" => {
                if let Some(sr) = val.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.stop_reason = Some(sr.to_string());
                }
                if let Some(out) = val
                    .pointer("/usage/output_tokens")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                {
                    self.output_tokens = Some(out);
                }
            }
            "error" => {
                let err_msg = val
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("upstream stream error");
                return Err(invalid_stream_err("anthropic_compatible", err_msg));
            }
            _ => {}
        }
        Ok(())
    }

    pub fn finish(self) -> Result<AiCompletionResponse, PortError> {
        if self.stop_reason.as_deref() == Some("refusal") {
            return Err(PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                "anthropic_compatible refused completion (stop_reason=refusal)",
                false,
            ));
        }
        if self.content.trim().is_empty() {
            let sr = self
                .stop_reason
                .as_deref()
                .map(|r| format!(" (stop_reason={r})"))
                .unwrap_or_default();
            return Err(PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!("anthropic_compatible stream missing text content blocks{sr}"),
                false,
            ));
        }
        let total_tokens = match (self.input_tokens, self.output_tokens) {
            (Some(i), Some(o)) => Some(i.saturating_add(o)),
            _ => None,
        };
        Ok(AiCompletionResponse {
            provider_id: "anthropic_compatible".to_string(),
            model_id: self.model_id,
            request_id: self.request_id,
            content: self.content,
            usage: TokenUsage {
                input_tokens: self.input_tokens,
                output_tokens: self.output_tokens,
                total_tokens,
            },
        })
    }
}

//! Gemini & Ollama streaming accumulators (`CORE-P2-1`).

use p2a_ports::{
    port_error_codes, AiCompletionResponse, AiDeltaSink, PortError, PortErrorCategory, TokenUsage,
};
use serde_json::Value;

use crate::ai::streaming_parsers::{invalid_stream_err, parse_sse_data_line};

/// Accumulates Google Gemini `streamGenerateContent?alt=sse` chunks into [`AiCompletionResponse`].
#[derive(Debug)]
pub struct GeminiStreamAccumulator {
    request_id: String,
    model_id: String,
    content: String,
    usage: TokenUsage,
    finish_reason: Option<String>,
    thoughts_tokens: Option<u64>,
    saw_thought: bool,
}

impl GeminiStreamAccumulator {
    pub fn new(request_id: &str, model_id: &str) -> Self {
        Self {
            request_id: request_id.to_string(),
            model_id: model_id.to_string(),
            content: String::new(),
            usage: TokenUsage::default(),
            finish_reason: None,
            thoughts_tokens: None,
            saw_thought: false,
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
        let val: Value = serde_json::from_str(data)
            .map_err(|e| invalid_stream_err("gemini", format!("malformed SSE JSON: {e}")))?;
        if let Some(cand) = val
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        {
            if let Some(fr) = cand.get("finishReason").and_then(Value::as_str) {
                self.finish_reason = Some(fr.to_string());
            }
            if let Some(parts) = cand.pointer("/content/parts").and_then(Value::as_array) {
                for part in parts {
                    if part.get("thought").and_then(Value::as_bool) == Some(true) {
                        self.saw_thought = true;
                        continue;
                    }
                    if let Some(txt) = part.get("text").and_then(Value::as_str) {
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
        if let Some(um) = val.get("usageMetadata") {
            self.thoughts_tokens = um
                .get("thoughtsTokenCount")
                .and_then(Value::as_u64)
                .or(self.thoughts_tokens);
            self.usage.input_tokens = um
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .or(self.usage.input_tokens);
            self.usage.output_tokens = um
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .or(self.usage.output_tokens);
            self.usage.total_tokens = um
                .get("totalTokenCount")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .or(self.usage.total_tokens);
        }
        Ok(())
    }

    pub fn finish(self) -> Result<AiCompletionResponse, PortError> {
        if self.content.trim().is_empty() {
            let fr = self.finish_reason.as_deref().unwrap_or("unknown");
            let th = self
                .thoughts_tokens
                .map_or_else(|| "none".to_string(), |n| n.to_string());
            let msg = if self.finish_reason.as_deref() == Some("MAX_TOKENS") || self.saw_thought {
                format!(
                    "Gemini model '{}' streamed empty answer text (finishReason={fr}, thoughtsTokenCount={th})",
                    self.model_id
                )
            } else {
                format!(
                    "Gemini stream missing non-thought text part (model={}, finishReason={fr}, thoughtsTokenCount={th})",
                    self.model_id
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
            provider_id: "gemini".to_string(),
            model_id: self.model_id,
            request_id: self.request_id,
            content: self.content,
            usage: self.usage,
        })
    }
}

/// Accumulates Ollama NDJSON chat chunks into [`AiCompletionResponse`].
#[derive(Debug)]
pub struct OllamaStreamAccumulator {
    request_id: String,
    model_id: String,
    content: String,
    input_tokens: Option<u32>,
    output_tokens: Option<u32>,
}

impl OllamaStreamAccumulator {
    pub fn new(request_id: &str, fallback_model: &str) -> Self {
        Self {
            request_id: request_id.to_string(),
            model_id: fallback_model.to_string(),
            content: String::new(),
            input_tokens: None,
            output_tokens: None,
        }
    }

    pub fn push_line(
        &mut self,
        line: &str,
        sink: Option<&dyn AiDeltaSink>,
    ) -> Result<(), PortError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let val: Value = serde_json::from_str(trimmed)
            .map_err(|e| invalid_stream_err("ollama", format!("malformed NDJSON: {e}")))?;
        if let Some(err) = val.get("error").and_then(Value::as_str) {
            return Err(invalid_stream_err("ollama", err));
        }
        if let Some(m) = val
            .get("model")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.model_id = m.to_string();
        }
        if let Some(chunk) = val.pointer("/message/content").and_then(Value::as_str) {
            if !chunk.is_empty() {
                self.content.push_str(chunk);
                if let Some(s) = sink {
                    s.on_delta(chunk);
                }
            }
        }
        if val.get("done").and_then(Value::as_bool) == Some(true) {
            self.input_tokens = val
                .get("prompt_eval_count")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            self.output_tokens = val
                .get("eval_count")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
        }
        Ok(())
    }

    pub fn finish(self) -> Result<AiCompletionResponse, PortError> {
        if self.content.trim().is_empty() {
            return Err(PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                "Ollama stream returned empty message.content",
                false,
            ));
        }
        let total_tokens = match (self.input_tokens, self.output_tokens) {
            (Some(a), Some(b)) => Some(a.saturating_add(b)),
            _ => None,
        };
        Ok(AiCompletionResponse {
            provider_id: "ollama".to_string(),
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

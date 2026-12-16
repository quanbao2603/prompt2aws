//! AWS Bedrock `ConverseStream` binary EventStream decoder & streaming executor (`CORE-P2-1`).

use std::sync::Arc;
use std::time::Instant;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiDeltaSink, AiRetryObserver,
    CancellationCheck, PortError, PortErrorCategory, TokenUsage,
};
use serde_json::Value;

use crate::shared::http_transport::{
    read_bounded_response_bytes, read_streaming_binary_chunks, send_with_cancel,
    validate_and_get_pooled_client, SendOutcome,
};
use crate::shared::retry_policy::{classify_http_status, classify_transport_error};

use super::payload::{
    bedrock_err, build_bedrock_converse_request_body, parse_bedrock_converse_response_body,
    validate_bedrock_model_id,
};
use super::sigv4::{resolve_bedrock_action_url, resolve_bedrock_credentials, sign_bedrock_post};
use super::BedrockAdapter;

const PRELUDE_LEN: usize = 12;
const MESSAGE_CRC_LEN: usize = 4;
const MIN_FRAME_LEN: usize = PRELUDE_LEN + MESSAGE_CRC_LEN;
const MAX_EVENT_FRAME_BYTES: usize = 1024 * 1024;

impl BedrockAdapter {
    pub(super) async fn execute_converse_streaming(
        &self,
        request: AiCompletionRequest,
        cancel: &dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
        delta_sink: Arc<dyn AiDeltaSink>,
    ) -> Result<AiCompletionResponse, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let started = Instant::now();
        let model = validate_bedrock_model_id(
            request
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .unwrap_or(&self.default_model),
        )?
        .to_string();

        let base = self.base_endpoint();
        let (url, host_header, canonical_uri) =
            resolve_bedrock_action_url(&self.policy, &base, &model, "converse-stream")?;
        let (_endpoint, pooled_client) = validate_and_get_pooled_client(
            &self.policy,
            &url,
            self.http_cfg.connect_timeout,
            self.http_cfg.total_timeout,
        )
        .await?;
        let creds = resolve_bedrock_credentials(&self.secret_store).await?;
        let body_val = build_bedrock_converse_request_body(&request)?;
        let body_bytes = serde_json::to_vec(&body_val).map_err(|err| {
            bedrock_err(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed serializing Bedrock ConverseStream request: {err}"),
                false,
            )
        })?;

        let remaining = self
            .http_cfg
            .overall_deadline
            .saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(bedrock_err(
                port_error_codes::TIMEOUT,
                PortErrorCategory::Timeout,
                "bedrock request deadline exceeded",
                false,
            ));
        }
        let attempt_timeout = remaining.min(self.http_cfg.total_timeout);
        let signed = sign_bedrock_post(
            &creds,
            &self.region,
            &host_header,
            &canonical_uri,
            &body_bytes,
        );
        let mut rb = pooled_client
            .post(&url)
            .timeout(attempt_timeout)
            .header("Content-Type", "application/json")
            .header(
                "Accept",
                "application/vnd.amazon.eventstream, application/json",
            )
            .body(body_bytes);
        for (k, v) in signed {
            rb = rb.header(k, v);
        }
        let mut resp = match send_with_cancel(rb, attempt_timeout, cancel).await {
            SendOutcome::Response(r) => r,
            SendOutcome::Cancelled => return Err(PortError::cancelled()),
            SendOutcome::Transport(e) => return Err(classify_transport_error("bedrock", &e)),
            SendOutcome::TimedOut => {
                return Err(bedrock_err(
                    port_error_codes::TIMEOUT,
                    PortErrorCategory::Timeout,
                    "bedrock request timed out",
                    true,
                ))
            }
        };
        let status = resp.status().as_u16();
        if matches!(status, 400 | 404 | 405 | 501) {
            let out = self.execute_converse(request, cancel, observer).await?;
            delta_sink.on_delta(&out.content);
            return Ok(out);
        }
        if !(200..300).contains(&status) {
            let buf = read_bounded_response_bytes(
                "bedrock",
                &mut resp,
                self.http_cfg.max_response_bytes,
                cancel,
            )
            .await?;
            let text = String::from_utf8_lossy(&buf);
            return Err(classify_http_status("bedrock", status, &text));
        }

        let is_json = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("json"));
        if is_json {
            let buf = read_bounded_response_bytes(
                "bedrock",
                &mut resp,
                self.http_cfg.max_response_bytes,
                cancel,
            )
            .await?;
            let text = String::from_utf8(buf).map_err(|_| {
                bedrock_err(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    "bedrock returned non-UTF-8 response body",
                    false,
                )
            })?;
            let out = parse_bedrock_converse_response_body(&text, &request.request_id, &model)?;
            delta_sink.on_delta(&out.content);
            return Ok(out);
        }

        let mut acc = BedrockEventStreamAccumulator::new(&request.request_id, &model);
        read_streaming_binary_chunks(
            "bedrock",
            &mut resp,
            &self.http_cfg,
            started,
            cancel,
            &mut |chunk| acc.push_bytes(chunk, Some(delta_sink.as_ref())),
        )
        .await?;
        acc.finish()
    }
}

/// Incremental AWS `application/vnd.amazon.eventstream` binary frame decoder for `ConverseStream`.
#[derive(Debug)]
pub struct BedrockEventStreamAccumulator {
    request_id: String,
    model_id: String,
    buf: Vec<u8>,
    content: String,
    usage: TokenUsage,
    stop_reason: Option<String>,
}

impl BedrockEventStreamAccumulator {
    pub fn new(request_id: &str, model_id: &str) -> Self {
        Self {
            request_id: request_id.to_string(),
            model_id: model_id.to_string(),
            buf: Vec::new(),
            content: String::new(),
            usage: TokenUsage::default(),
            stop_reason: None,
        }
    }

    pub fn push_bytes(
        &mut self,
        chunk: &[u8],
        sink: Option<&dyn AiDeltaSink>,
    ) -> Result<(), PortError> {
        self.buf.extend_from_slice(chunk);
        loop {
            if self.buf.len() < PRELUDE_LEN {
                break;
            }
            let total_len =
                u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
            let headers_len =
                u32::from_be_bytes([self.buf[4], self.buf[5], self.buf[6], self.buf[7]]) as usize;
            if !(MIN_FRAME_LEN..=MAX_EVENT_FRAME_BYTES).contains(&total_len)
                || headers_len > total_len - MIN_FRAME_LEN
            {
                return Err(bedrock_err(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    "bedrock converse-stream returned malformed EventStream prelude",
                    false,
                ));
            }
            if self.buf.len() < total_len {
                break;
            }
            let headers_slice = &self.buf[PRELUDE_LEN..PRELUDE_LEN + headers_len];
            let payload_slice = &self.buf[PRELUDE_LEN + headers_len..total_len - MESSAGE_CRC_LEN];
            let (message_type, event_type) = parse_eventstream_headers(headers_slice)?;
            let payload_val: Option<Value> = if payload_slice.is_empty() {
                None
            } else {
                Some(serde_json::from_slice(payload_slice).map_err(|e| {
                    bedrock_err(
                        port_error_codes::INVALID_RESPONSE,
                        PortErrorCategory::InvalidResponse,
                        format!("bedrock converse-stream payload invalid JSON: {e}"),
                        false,
                    )
                })?)
            };
            if let Some(val) = payload_val {
                self.handle_frame_value(
                    message_type.as_deref(),
                    event_type.as_deref(),
                    &val,
                    sink,
                )?;
            }
            self.buf.drain(..total_len);
        }
        Ok(())
    }

    fn handle_frame_value(
        &mut self,
        message_type: Option<&str>,
        event_type: Option<&str>,
        val: &Value,
        sink: Option<&dyn AiDeltaSink>,
    ) -> Result<(), PortError> {
        if matches!(message_type, Some("exception" | "error")) {
            let msg = val
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("bedrock stream exception");
            return Err(bedrock_err(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                msg,
                false,
            ));
        }
        match event_type {
            Some("contentBlockDelta") => {
                if let Some(txt) = val.pointer("/delta/text").and_then(Value::as_str) {
                    if !txt.is_empty() {
                        self.content.push_str(txt);
                        if let Some(s) = sink {
                            s.on_delta(txt);
                        }
                    }
                }
            }
            Some("metadata") => {
                if let Some(u) = val.get("usage") {
                    self.usage.input_tokens = u
                        .get("inputTokens")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok())
                        .or(self.usage.input_tokens);
                    self.usage.output_tokens = u
                        .get("outputTokens")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok())
                        .or(self.usage.output_tokens);
                    self.usage.total_tokens = u
                        .get("totalTokens")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok())
                        .or(self.usage.total_tokens);
                }
            }
            Some("messageStop") => {
                if let Some(sr) = val.get("stopReason").and_then(Value::as_str) {
                    self.stop_reason = Some(sr.to_string());
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn finish(self) -> Result<AiCompletionResponse, PortError> {
        if !self.buf.is_empty() {
            return Err(bedrock_err(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                "bedrock converse-stream ended with truncated EventStream frame",
                false,
            ));
        }
        if self.content.trim().is_empty() {
            let sr = self.stop_reason.as_deref().unwrap_or("unknown");
            return Err(bedrock_err(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!("bedrock converse-stream missing text content (stopReason={sr})"),
                false,
            ));
        }
        let mut usage = self.usage;
        if usage.total_tokens.is_none() {
            usage.total_tokens = usage
                .input_tokens
                .and_then(|i| usage.output_tokens.map(|o| i.saturating_add(o)));
        }
        Ok(AiCompletionResponse {
            provider_id: "bedrock".to_string(),
            model_id: self.model_id,
            request_id: self.request_id,
            content: self.content,
            usage,
        })
    }
}

fn parse_eventstream_headers(bytes: &[u8]) -> Result<(Option<String>, Option<String>), PortError> {
    let mut pos = 0usize;
    let mut message_type = None;
    let mut event_type = None;
    while pos < bytes.len() {
        let name_len = *bytes.get(pos).ok_or_else(malformed_hdr_err)? as usize;
        pos += 1;
        let name_end = pos + name_len;
        if name_end > bytes.len() {
            return Err(malformed_hdr_err());
        }
        let name = std::str::from_utf8(&bytes[pos..name_end]).map_err(|_| malformed_hdr_err())?;
        pos = name_end;
        let vtype = *bytes.get(pos).ok_or_else(malformed_hdr_err)?;
        pos += 1;
        let skip = match vtype {
            0 | 1 => 0usize,
            2 => 1,
            3 => 2,
            4 | 9 => 4,
            5 | 8 => 8,
            6 | 7 => {
                if pos + 2 > bytes.len() {
                    return Err(malformed_hdr_err());
                }
                let len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
                pos += 2;
                if pos + len > bytes.len() {
                    return Err(malformed_hdr_err());
                }
                if vtype == 7 {
                    let val = std::str::from_utf8(&bytes[pos..pos + len])
                        .map_err(|_| malformed_hdr_err())?;
                    if name == ":message-type" {
                        message_type = Some(val.to_string());
                    } else if name == ":event-type" {
                        event_type = Some(val.to_string());
                    }
                }
                len
            }
            10 => 16,
            _ => return Err(malformed_hdr_err()),
        };
        pos += skip;
    }
    Ok((message_type, event_type))
}

fn malformed_hdr_err() -> PortError {
    bedrock_err(
        port_error_codes::INVALID_RESPONSE,
        PortErrorCategory::InvalidResponse,
        "bedrock converse-stream malformed EventStream header",
        false,
    )
}

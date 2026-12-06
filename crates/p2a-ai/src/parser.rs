//! Wire-contract parser enforcing `p2a_schema::parse_ai_wire_response` on every AI output.

use p2a_schema::{parse_ai_wire_response, TopologyPatch};
use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{ai_error_codes, AiError};

/// Maximum accepted raw AI response size (1 MiB) before JSON parsing.
pub const MAX_AI_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_REDACTED_TAIL_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TruncatedResponseDiagnostic {
    pub parser_offset: usize,
    pub unclosed_depth: usize,
    pub in_string: bool,
    pub response_sha256: String,
    pub redacted_tail: String,
}

enum JsonObjectScan<'a> {
    NoOpenBrace,
    Complete(&'a str),
    Truncated {
        parser_offset: usize,
        unclosed_depth: usize,
        in_string: bool,
    },
}

/// Inspects `raw_text` for an unclosed JSON object (`RESPONSE_TRUNCATED`) without leaking secrets.
pub fn inspect_wire_truncation(raw_text: &str) -> Option<TruncatedResponseDiagnostic> {
    let trimmed = raw_text.trim();
    let unwrapped = unwrap_markdown_fence(trimmed).trim();
    match scan_json_object(unwrapped) {
        JsonObjectScan::Truncated {
            parser_offset,
            unclosed_depth,
            in_string,
        } => {
            let response_sha256 = hex::encode(Sha256::digest(raw_text.as_bytes()));
            let (redacted, _) = Redactor::new().redact_text(raw_text);
            let mut tail_rev: Vec<char> = redacted
                .chars()
                .rev()
                .take(MAX_REDACTED_TAIL_CHARS)
                .collect();
            tail_rev.reverse();
            let redacted_tail: String = tail_rev.into_iter().collect();
            Some(TruncatedResponseDiagnostic {
                parser_offset,
                unclosed_depth,
                in_string,
                response_sha256,
                redacted_tail,
            })
        }
        _ => None,
    }
}

/// Strips optional markdown JSON fences, enforces byte limits, detects truncated JSON,
/// and runs `parse_ai_wire_response`.
pub fn extract_and_parse_wire_patch(raw_text: &str) -> Result<TopologyPatch, AiError> {
    if raw_text.len() > MAX_AI_RESPONSE_BYTES {
        return Err(AiError::WireContract {
            code: ai_error_codes::RESPONSE_TOO_LARGE,
            message: format!(
                "AI response size {} exceeds maximum {} bytes",
                raw_text.len(),
                MAX_AI_RESPONSE_BYTES
            ),
        });
    }

    if raw_text.contains("<mxCell")
        || raw_text.contains("<mxfile")
        || raw_text.contains("<mxGraphModel")
    {
        return parse_ai_wire_response(raw_text).map_err(|err| AiError::WireContract {
            code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
            message: err.to_string(),
        });
    }

    let trimmed = raw_text.trim();
    let unwrapped = unwrap_markdown_fence(trimmed).trim();
    match scan_json_object(unwrapped) {
        JsonObjectScan::Truncated { .. } => {
            if let Some(diag) = inspect_wire_truncation(raw_text) {
                return Err(AiError::WireContract {
                    code: ai_error_codes::RESPONSE_TRUNCATED,
                    message: format!(
                        "AI response truncated before closing JSON object (parser_offset={}, unclosed_depth={}, in_string={}, response_sha256={}, tail={:?})",
                        diag.parser_offset,
                        diag.unclosed_depth,
                        diag.in_string,
                        diag.response_sha256,
                        diag.redacted_tail
                    ),
                });
            }
            parse_ai_wire_response(unwrapped).map_err(|err| AiError::WireContract {
                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                message: err.to_string(),
            })
        }
        JsonObjectScan::Complete(cleaned) => {
            parse_ai_wire_response(cleaned).map_err(|err| AiError::WireContract {
                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                message: err.to_string(),
            })
        }
        JsonObjectScan::NoOpenBrace => {
            parse_ai_wire_response(unwrapped).map_err(|err| AiError::WireContract {
                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                message: err.to_string(),
            })
        }
    }
}

fn unwrap_markdown_fence(trimmed: &str) -> &str {
    if let Some(after_open) = trimmed.strip_prefix("```") {
        let body = match after_open.find('\n') {
            Some(nl) => &after_open[nl + 1..],
            None => after_open,
        };
        if let Some(end_idx) = body.rfind("```") {
            return body[..end_idx].trim();
        }
        return body.trim();
    }

    if let Some(fence_idx) = trimmed.find("```") {
        let first_brace = trimmed.find('{').unwrap_or(usize::MAX);
        if !trimmed.starts_with('{') && fence_idx < first_brace {
            let after_open = &trimmed[fence_idx + 3..];
            let body = match after_open.find('\n') {
                Some(nl) => &after_open[nl + 1..],
                None => after_open,
            };
            if let Some(end_idx) = body.rfind("```") {
                return body[..end_idx].trim();
            }
            return body.trim();
        }
    }

    trimmed
}

fn scan_json_object(s: &str) -> JsonObjectScan<'_> {
    let Some(start) = s.find('{') else {
        return JsonObjectScan::NoOpenBrace;
    };
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut last_offset = start;

    for (rel_idx, ch) in s[start..].char_indices() {
        last_offset = start + rel_idx + ch.len_utf8();
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return JsonObjectScan::Complete(&s[start..last_offset]);
                }
            }
            _ => {}
        }
    }

    JsonObjectScan::Truncated {
        parser_offset: last_offset,
        unclosed_depth: depth,
        in_string,
    }
}

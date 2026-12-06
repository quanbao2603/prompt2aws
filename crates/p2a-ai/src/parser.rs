//! Wire-contract parser enforcing `p2a_schema::parse_ai_wire_response` on every AI output.

use p2a_schema::{parse_ai_wire_response, TopologyPatch};

use crate::error::{ai_error_codes, AiError};

/// Maximum accepted raw AI response size (1 MiB) before JSON parsing.
pub const MAX_AI_RESPONSE_BYTES: usize = 1024 * 1024;

/// Strips optional markdown JSON fences, enforces byte limits, and runs `parse_ai_wire_response`.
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

    let cleaned = strip_markdown_json_fence(raw_text);
    parse_ai_wire_response(cleaned).map_err(|err| AiError::WireContract {
        code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
        message: err.to_string(),
    })
}

fn strip_markdown_json_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    let unwrapped = unwrap_markdown_fence(trimmed).trim();
    extract_outermost_json_object(unwrapped)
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

fn extract_outermost_json_object(s: &str) -> &str {
    let Some(start) = s.find('{') else {
        return s;
    };
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for (rel_idx, ch) in s[start..].char_indices() {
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
                    return &s[start..start + rel_idx + ch.len_utf8()];
                }
            }
            _ => {}
        }
    }

    &s[start..]
}

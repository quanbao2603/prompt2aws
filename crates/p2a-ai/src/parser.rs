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

    let cleaned = strip_markdown_json_fence(raw_text);
    parse_ai_wire_response(cleaned).map_err(|err| AiError::WireContract {
        code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
        message: err.to_string(),
    })
}

fn strip_markdown_json_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_open) = trimmed.strip_prefix("```") {
        // Strip optional language tag on the opening fence line (`json`, `JSON`, etc.).
        let body = match after_open.find('\n') {
            Some(nl) => &after_open[nl + 1..],
            None => after_open,
        };
        if let Some(end_idx) = body.rfind("```") {
            return body[..end_idx].trim();
        }
    }
    trimmed
}

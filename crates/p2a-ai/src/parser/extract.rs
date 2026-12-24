//! Markdown fence extraction, JSON object boundary scanning, and truncation diagnostics.

use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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

pub(super) enum JsonObjectScan<'a> {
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
            let trimmed_end = raw_text.trim_end();
            let trailing_ws_bytes = raw_text.len().saturating_sub(trimmed_end.len());
            let redactor = Redactor::new();
            let redacted_tail = if trailing_ws_bytes >= 32 {
                let suffix = format!(" [+{trailing_ws_bytes}B whitespace loop]");
                let tail_budget = MAX_REDACTED_TAIL_CHARS.saturating_sub(suffix.chars().count());
                let (redacted, _) = redactor.redact_text(trimmed_end);
                let mut tail = tail_chars(&redacted, tail_budget);
                tail.push_str(&suffix);
                tail
            } else {
                let (redacted, _) = redactor.redact_text(raw_text);
                tail_chars(&redacted, MAX_REDACTED_TAIL_CHARS)
            };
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

fn tail_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    match s.char_indices().rev().nth(max_chars - 1) {
        Some((idx, _)) => s[idx..].to_string(),
        None => s.to_string(),
    }
}

pub(super) fn unwrap_markdown_fence(trimmed: &str) -> &str {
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

pub(super) fn scan_json_object(s: &str) -> JsonObjectScan<'_> {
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

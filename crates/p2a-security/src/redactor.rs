//! Deterministic, ReDoS-free secret redactor for prompts, logs, errors, and JSON payloads.

use serde::{Deserialize, Serialize};
use serde_json::Value;

const REDACTED_MARKER: &str = "[REDACTED]";

const SENSITIVE_FIELD_NAMES: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "api_key",
    "apikey",
    "access_token",
    "refresh_token",
    "private_key",
    "client_secret",
    "aws_secret_access_key",
    "aws_session_token",
    "authorization",
    "x-api-key",
    "x-goog-api-key",
    "credential",
    "token",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactionReport {
    pub redacted_count: usize,
    pub categories: Vec<String>,
}

impl RedactionReport {
    fn record(&mut self, category: &str) {
        self.redacted_count += 1;
        if !self.categories.iter().any(|c| c == category) {
            self.categories.push(category.to_string());
        }
    }
}

/// Deterministic secret scanner and redactor (safe for untrusted inputs; linear time).
#[derive(Debug, Clone, Copy, Default)]
pub struct Redactor;

impl Redactor {
    pub fn new() -> Self {
        Self
    }

    /// Redacts known secret patterns from arbitrary text and reports counts/categories.
    pub fn redact_text(&self, input: &str) -> (String, RedactionReport) {
        let mut report = RedactionReport::default();
        let step1 = redact_pem_blocks(input, &mut report);
        let step2 = redact_prefixed_tokens(&step1, &mut report);
        let step3 = redact_bearer_and_basic(&step2, &mut report);
        let step4 = redact_jwt_tokens(&step3, &mut report);
        let step5 = redact_key_value_secrets(&step4, &mut report);
        (step5, report)
    }

    /// Convenience helper returning `true` when any secret pattern is detected.
    pub fn contains_secret(&self, input: &str) -> bool {
        let (_, report) = self.redact_text(input);
        report.redacted_count > 0
    }

    /// Recursively redacts sensitive keys and secret-like string values inside a JSON tree.
    pub fn redact_json_value(&self, value: &mut Value) -> RedactionReport {
        let mut report = RedactionReport::default();
        self.redact_json_inner(value, &mut report);
        report
    }

    fn redact_json_inner(&self, value: &mut Value, report: &mut RedactionReport) {
        match value {
            Value::String(s) => {
                let (clean, sub) = self.redact_text(s);
                if sub.redacted_count > 0 {
                    *s = clean;
                    report.redacted_count += sub.redacted_count;
                    for c in sub.categories {
                        if !report.categories.contains(&c) {
                            report.categories.push(c);
                        }
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.redact_json_inner(item, report);
                }
            }
            Value::Object(map) => {
                for (k, v) in map.iter_mut() {
                    if is_sensitive_key_name(k) {
                        *v = Value::String(REDACTED_MARKER.to_string());
                        report.record("sensitive_field");
                    } else {
                        self.redact_json_inner(v, report);
                    }
                }
            }
            _ => {}
        }
    }
}

fn is_sensitive_key_name(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    SENSITIVE_FIELD_NAMES
        .iter()
        .any(|needle| lower == *needle || lower.ends_with(&format!("_{needle}")))
}

fn redact_pem_blocks(input: &str, report: &mut RedactionReport) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(begin_idx) = rest.find("-----BEGIN ") {
        let after_begin = &rest[begin_idx..];
        let Some(header_end) = after_begin.find("-----") else {
            break;
        };
        let header_line_end = after_begin[header_end + 5..]
            .find("-----")
            .map(|i| header_end + 5 + i + 5);
        let Some(end_of_begin_marker) = header_line_end else {
            out.push_str(&rest[..begin_idx + 11]);
            rest = &rest[begin_idx + 11..];
            continue;
        };
        let header = &after_begin[..end_of_begin_marker];
        if header.to_ascii_uppercase().contains("PRIVATE KEY") {
            out.push_str(&rest[..begin_idx]);
            out.push_str(REDACTED_MARKER);
            report.record("private_key_pem");
            if let Some(end_marker) = after_begin[end_of_begin_marker..].find("-----END ") {
                let tail_start = end_of_begin_marker + end_marker;
                let tail = &after_begin[tail_start..];
                if let Some(final_dashes) = tail[9..].find("-----") {
                    rest = &tail[9 + final_dashes + 5..];
                    continue;
                }
            }
            return out;
        }
        out.push_str(&rest[..begin_idx + end_of_begin_marker]);
        rest = &rest[begin_idx + end_of_begin_marker..];
    }
    out.push_str(rest);
    out
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b'+')
}

fn redact_prefixed_tokens(input: &str, report: &mut RedactionReport) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while i < bytes.len() {
        let slice = &input[i..];

        // AWS Access Key ID: AKIA / ASIA + 16 uppercase alphanumeric characters.
        if (slice.starts_with("AKIA") || slice.starts_with("ASIA")) && slice.len() >= 20 {
            let candidate = &bytes[i + 4..i + 20];
            let prev_boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_boundary = i + 20 == bytes.len() || !bytes[i + 20].is_ascii_alphanumeric();
            if prev_boundary
                && next_boundary
                && candidate
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                out.push_str(REDACTED_MARKER);
                report.record("aws_access_key");
                i += 20;
                continue;
            }
        }

        // Known provider key prefixes: OpenAI (sk-), Google/Gemini (AIza), GitHub (ghp_/gho_), Slack (xoxb-/xoxp-).
        let matched_prefix: Option<(&str, usize, &str)> = if slice.starts_with("sk-proj-") {
            Some(("sk-proj-", 20, "openai_api_key"))
        } else if slice.starts_with("sk-") {
            Some(("sk-", 16, "openai_api_key"))
        } else if slice.starts_with("AIza") {
            Some(("AIza", 32, "google_api_key"))
        } else if slice.starts_with("ghp_") || slice.starts_with("gho_") {
            Some((&slice[..4], 24, "github_token"))
        } else if slice.starts_with("xoxb-") || slice.starts_with("xoxp-") {
            Some((&slice[..5], 20, "slack_token"))
        } else {
            None
        };

        if let Some((prefix, min_len, category)) = matched_prefix {
            let prev_boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if prev_boundary {
                let mut end = i + prefix.len();
                while end < bytes.len() && is_token_char(bytes[end]) {
                    end += 1;
                }
                if end - i >= min_len {
                    out.push_str(REDACTED_MARKER);
                    report.record(category);
                    i = end;
                    continue;
                }
            }
        }

        if let Some(ch) = slice.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

fn redact_bearer_and_basic(input: &str, report: &mut RedactionReport) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        let next_bearer = lower.find("bearer ");
        let next_basic = lower.find("basic ");
        let pos = match (next_bearer, next_basic) {
            (Some(a), Some(b)) => Some((a.min(b), if a <= b { 7 } else { 6 })),
            (Some(a), None) => Some((a, 7)),
            (None, Some(b)) => Some((b, 6)),
            (None, None) => None,
        };

        let Some((idx, scheme_len)) = pos else {
            out.push_str(rest);
            break;
        };

        out.push_str(&rest[..idx + scheme_len]);
        let after = &rest[idx + scheme_len..];
        let mut end = 0usize;
        for (byte_idx, ch) in after.char_indices() {
            if ch.is_whitespace() || matches!(ch, '"' | '\'' | ',' | ';' | ')' | '}') {
                break;
            }
            end = byte_idx + ch.len_utf8();
        }
        if end >= 8 && !after[..end].starts_with(REDACTED_MARKER) {
            out.push_str(REDACTED_MARKER);
            report.record("auth_header_token");
            rest = &after[end..];
        } else {
            out.push_str(&after[..end]);
            rest = &after[end..];
        }
    }
    out
}

fn redact_jwt_tokens(input: &str, report: &mut RedactionReport) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(idx) = rest.find("eyJ") {
        let before_ok = idx == 0 || !rest.as_bytes()[idx - 1].is_ascii_alphanumeric();
        out.push_str(&rest[..idx]);
        let candidate = &rest[idx..];
        if before_ok {
            let mut end = 0usize;
            for (bi, ch) in candidate.char_indices() {
                if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
                    end = bi + ch.len_utf8();
                } else {
                    break;
                }
            }
            let tok = &candidate[..end];
            let dot_count = tok.bytes().filter(|b| *b == b'.').count();
            if dot_count == 2 && tok.len() >= 30 {
                out.push_str(REDACTED_MARKER);
                report.record("jwt_token");
                rest = &candidate[end..];
                continue;
            }
        }
        out.push_str("eyJ");
        rest = &candidate[3..];
    }
    out.push_str(rest);
    out
}

fn redact_key_value_secrets(input: &str, report: &mut RedactionReport) -> String {
    let mut lines = Vec::new();
    for line in input.split_inclusive('\n') {
        let has_nl = line.ends_with('\n');
        let body = line.strip_suffix('\n').unwrap_or(line);
        let cleaned = redact_kv_line(body, report);
        lines.push(cleaned);
        if has_nl {
            lines.push("\n".to_string());
        }
    }
    lines.concat()
}

fn redact_kv_line(line: &str, report: &mut RedactionReport) -> String {
    let lower = line.to_ascii_lowercase();
    for key in SENSITIVE_FIELD_NAMES {
        if let Some(pos) = lower.find(key) {
            let after_key_idx = pos + key.len();
            let after_key = &line[after_key_idx..];
            let trimmed = after_key.trim_start_matches(['"', '\'', ' ']);
            let sep_len = if trimmed.starts_with('=') || trimmed.starts_with(':') {
                1
            } else {
                continue;
            };
            let prefix_len = after_key_idx + (after_key.len() - trimmed.len()) + sep_len;
            let val_part = &line[prefix_len..];
            let val_trimmed = val_part.trim();
            if val_trimmed.is_empty()
                || val_trimmed == REDACTED_MARKER
                || val_trimmed == "\"[REDACTED]\""
                || val_trimmed == "{}"
                || val_trimmed == "null"
            {
                continue;
            }
            let leading_ws = val_part.len() - val_part.trim_start().len();
            let mut out = String::with_capacity(line.len());
            out.push_str(&line[..prefix_len + leading_ws]);
            out.push_str(REDACTED_MARKER);
            report.record("key_value_secret");
            return out;
        }
    }
    line.to_string()
}

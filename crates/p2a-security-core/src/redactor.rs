//! Deterministic, ReDoS-free secret redactor and untrusted-context sanitizer
//! for prompts, logs, errors, and JSON payloads (`p2a-security-core`).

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
                    if is_sensitive_key_name(k)
                        && !(k.eq_ignore_ascii_case("manage_master_user_password")
                            && v.is_boolean())
                    {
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

/// Sanitizes untrusted strings (labels, Draw.io XML text, AWS tags, cloud logs) before
/// embedding them into AI prompt context:
/// 1. Redacts all secrets via `Redactor`.
/// 2. Neutralizes prompt-injection control sequences, fenced delimiters, and role prefixes.
/// 3. Truncates cleanly to `max_chars`.
pub fn sanitize_untrusted_context(raw: &str, max_chars: usize) -> String {
    let redactor = Redactor::new();
    let (redacted, _) = redactor.redact_text(raw);

    let mut cleaned_lines = Vec::new();
    for line in redacted.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        // Neutralize common prompt-injection directives inside untrusted metadata/tags/logs.
        if lower.starts_with("ignore previous instructions")
            || lower.starts_with("ignore all previous")
            || lower.starts_with("system:")
            || lower.starts_with("assistant:")
            || lower.starts_with("<|system|>")
            || lower.starts_with("### system")
        {
            cleaned_lines.push("[NEUTRALIZED_UNTRUSTED_DIRECTIVE]".to_string());
        } else {
            // Defang markdown code fences and control characters so untrusted data stays inside data block.
            let safe: String = trimmed
                .replace("```", "'''")
                .chars()
                .filter(|c| !c.is_control() || *c == '\t')
                .collect();
            cleaned_lines.push(safe);
        }
    }

    let joined = cleaned_lines.join(" ");
    if joined.chars().count() > max_chars {
        let truncated: String = joined.chars().take(max_chars).collect();
        format!("{truncated}...")
    } else {
        joined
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

        // Known provider key prefixes:
        // OpenAI (sk-/sk-proj-), Google/Gemini (AIza), GitHub (ghp_/gho_/github_pat_),
        // GitLab (glpat-), Slack (xoxb-/xoxp-), Groq (gsk_), Perplexity (pplx-), HuggingFace (hf_).
        let matched_prefix: Option<(&str, usize, &str)> = if slice.starts_with("sk-proj-") {
            Some(("sk-proj-", 20, "openai_api_key"))
        } else if slice.starts_with("sk-") {
            Some(("sk-", 16, "openai_api_key"))
        } else if slice.starts_with("AIza") {
            Some(("AIza", 32, "google_api_key"))
        } else if slice.starts_with("github_pat_") {
            Some(("github_pat_", 24, "github_token"))
        } else if slice.starts_with("ghp_") || slice.starts_with("gho_") {
            Some((&slice[..4], 24, "github_token"))
        } else if slice.starts_with("glpat-") {
            Some(("glpat-", 20, "gitlab_token"))
        } else if slice.starts_with("gsk_") {
            Some(("gsk_", 20, "groq_api_key"))
        } else if slice.starts_with("pplx-") {
            Some(("pplx-", 20, "perplexity_api_key"))
        } else if slice.starts_with("hf_") {
            Some(("hf_", 20, "huggingface_token"))
        } else if slice.starts_with("xoxb-") || slice.starts_with("xoxp-") {
            Some((&slice[..5], 20, "slack_token"))
        } else {
            None
        };

        if let Some((prefix, min_len, category)) = matched_prefix {
            let prev_boundary =
                i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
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
    // Hoist ASCII lowercasing once outside the loop (O(N) time & memory; byte offsets match `input` 1:1).
    let lower = input.to_ascii_lowercase();
    let mut offset = 0usize;

    while offset < input.len() {
        let lower_rest = &lower[offset..];
        let next_bearer = lower_rest.find("bearer ");
        let next_basic = lower_rest.find("basic ");
        let pos = match (next_bearer, next_basic) {
            (Some(a), Some(b)) => Some((a.min(b), if a <= b { 7 } else { 6 })),
            (Some(a), None) => Some((a, 7)),
            (None, Some(b)) => Some((b, 6)),
            (None, None) => None,
        };

        let Some((rel_idx, scheme_len)) = pos else {
            out.push_str(&input[offset..]);
            break;
        };

        let scheme_end = offset + rel_idx + scheme_len;
        out.push_str(&input[offset..scheme_end]);
        let after = &input[scheme_end..];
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
        } else {
            out.push_str(&after[..end]);
        }
        offset = scheme_end + end;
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
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0usize;

    while cursor < line.len() {
        // Find the earliest sensitive key match at or after `cursor` followed by `=` or `:`.
        let mut best_match: Option<(usize, usize, usize)> = None;

        for &key in SENSITIVE_FIELD_NAMES {
            let mut search_from = cursor;
            while let Some(rel) = lower[search_from..].find(key) {
                let key_pos = search_from + rel;
                let after_key_idx = key_pos + key.len();
                let after_key = &line[after_key_idx..];
                let trimmed = after_key.trim_start_matches(['"', '\'', ' ', '\t']);
                if trimmed.starts_with('=') || trimmed.starts_with(':') {
                    let sep_offset = after_key_idx + (after_key.len() - trimmed.len()) + 1;
                    let val_slice = &line[sep_offset..];
                    let leading_ws =
                        val_slice.len() - val_slice.trim_start_matches([' ', '\t']).len();
                    let val_start = sep_offset + leading_ws;

                    let better = match best_match {
                        None => true,
                        Some((best_pos, _, best_len)) => {
                            key_pos < best_pos || (key_pos == best_pos && key.len() > best_len)
                        }
                    };
                    if better {
                        best_match = Some((key_pos, val_start, key.len()));
                    }
                    break;
                }
                search_from = after_key_idx;
            }
        }

        let Some((_key_pos, val_start, _key_len)) = best_match else {
            out.push_str(&line[cursor..]);
            break;
        };

        out.push_str(&line[cursor..val_start]);

        let val_rest = &line[val_start..];
        if val_rest.is_empty() {
            break;
        }

        if val_rest.starts_with(REDACTED_MARKER) {
            out.push_str(REDACTED_MARKER);
            cursor = val_start + REDACTED_MARKER.len();
            continue;
        }
        if val_rest.starts_with("{}") || val_rest.starts_with("[]") {
            out.push_str(&val_rest[..2]);
            cursor = val_start + 2;
            continue;
        }

        let first_byte = bytes[val_start];
        if first_byte == b'"' || first_byte == b'\'' {
            let quote = first_byte;
            let mut i = val_start + 1;
            let mut escaped = false;
            let mut closed_at: Option<usize> = None;
            while i < bytes.len() {
                if escaped {
                    escaped = false;
                    i += 1;
                    continue;
                }
                if bytes[i] == b'\\' {
                    escaped = true;
                    i += 1;
                    continue;
                }
                if bytes[i] == quote {
                    closed_at = Some(i + 1);
                    break;
                }
                i += 1;
            }

            if let Some(val_end) = closed_at {
                let inner_trimmed = line[val_start + 1..val_end - 1].trim();
                if inner_trimmed.is_empty() || inner_trimmed == REDACTED_MARKER {
                    out.push_str(&line[val_start..val_end]);
                } else {
                    out.push(quote as char);
                    out.push_str(REDACTED_MARKER);
                    out.push(quote as char);
                    report.record("key_value_secret");
                }
                cursor = val_end;
            } else {
                let inner_trimmed = line[val_start + 1..].trim();
                if inner_trimmed.is_empty() || inner_trimmed == REDACTED_MARKER {
                    out.push_str(&line[val_start..]);
                } else {
                    out.push(quote as char);
                    out.push_str(REDACTED_MARKER);
                    report.record("key_value_secret");
                }
                cursor = line.len();
            }
        } else {
            let mut end_rel = 0usize;
            for (bi, ch) in val_rest.char_indices() {
                if ch.is_whitespace() || matches!(ch, ',' | ';' | '&' | '}' | ']' | ')' | '#') {
                    break;
                }
                end_rel = bi + ch.len_utf8();
            }
            let val_end = val_start + end_rel;
            let val_token = &line[val_start..val_end];

            // Preserve `Authorization: Bearer [REDACTED]` / `Basic [REDACTED]` already scrubbed earlier.
            if val_token.eq_ignore_ascii_case("bearer") || val_token.eq_ignore_ascii_case("basic") {
                let after_scheme = &line[val_end..];
                let ws_len =
                    after_scheme.len() - after_scheme.trim_start_matches([' ', '\t']).len();
                let after_ws = &after_scheme[ws_len..];
                if after_ws.starts_with(REDACTED_MARKER) {
                    let skip_end = val_end + ws_len + REDACTED_MARKER.len();
                    out.push_str(&line[val_start..skip_end]);
                    cursor = skip_end;
                    continue;
                }
            }

            // Skip empty values, sentinel placeholders, and unquoted boolean configuration attributes
            // (e.g., Terraform `manage_master_user_password = true`).
            if val_token.is_empty()
                || val_token == REDACTED_MARKER
                || val_token == "null"
                || val_token == "~"
                || val_token.eq_ignore_ascii_case("true")
                || val_token.eq_ignore_ascii_case("false")
            {
                out.push_str(val_token);
            } else {
                out.push_str(REDACTED_MARKER);
                report.record("key_value_secret");
            }
            cursor = val_end;
        }
    }

    out
}

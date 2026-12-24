//! Deterministic, ReDoS-free secret redactor and untrusted-context sanitizer
//! for prompts, logs, errors, and JSON payloads (`p2a-security-core`).

mod json_walk;
mod patterns;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use json_walk::redact_json_inner;
use patterns::{
    redact_bearer_and_basic, redact_jwt_tokens, redact_key_value_secrets, redact_pem_blocks,
    redact_prefixed_tokens,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactionReport {
    pub redacted_count: usize,
    pub categories: Vec<String>,
}

impl RedactionReport {
    pub(super) fn record(&mut self, category: &str) {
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
        redact_json_inner(value, &mut report, &mut |text| self.redact_text(text));
        report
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

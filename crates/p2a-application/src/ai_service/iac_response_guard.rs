//! LLM response parsing, filename/budget guardrails, and secret redaction for `EnhanceIac`.

use std::collections::BTreeMap;

use p2a_iac::IacTargetFormat;
use p2a_security_core::Redactor;
use serde::Deserialize;

use super::iac_hardening::valid_format_filename;
use crate::ApplicationError;

pub const MAX_ENHANCE_BASELINE_CONTEXT_BYTES: usize = 48_000;
pub const MAX_ENHANCE_OUTPUT_FILES: usize = 16;
pub const MAX_ENHANCE_OUTPUT_BYTES: usize = 512 * 1024;

#[derive(Debug, Deserialize)]
pub(super) struct LlmEnhanceJson {
    #[serde(default)]
    pub(super) summary: String,
    #[serde(default)]
    pub(super) highlights: Vec<String>,
    #[serde(default)]
    pub(super) files: BTreeMap<String, String>,
}

pub(super) fn strip_json_fences(raw: &str) -> &str {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix("```") {
        let after_lang = rest.find('\n').map(|idx| &rest[idx + 1..]).unwrap_or(rest);
        if let Some(end) = after_lang.rfind("```") {
            return after_lang[..end].trim();
        }
    }
    t
}

pub(super) fn build_baseline_block(baseline_files: &BTreeMap<String, String>) -> String {
    let mut baseline_block = String::new();
    let mut used_bytes = 0usize;
    for (name, content) in baseline_files {
        let entry = format!("\n--- FILE: {name} ---\n{content}\n");
        if used_bytes + entry.len() > MAX_ENHANCE_BASELINE_CONTEXT_BYTES {
            break;
        }
        used_bytes += entry.len();
        baseline_block.push_str(&entry);
    }
    baseline_block
}

pub(super) fn merge_llm_files_guarded(
    baseline: &BTreeMap<String, String>,
    raw_files: BTreeMap<String, String>,
    format: IacTargetFormat,
    redactor: &Redactor,
) -> (BTreeMap<String, String>, usize) {
    let mut merged = baseline.clone();
    let mut total_bytes = 0usize;
    let mut valid_count = 0usize;
    let mut out_redactions = 0usize;
    for (fname, content) in raw_files {
        if valid_count >= MAX_ENHANCE_OUTPUT_FILES {
            break;
        }
        if !valid_format_filename(&fname, format) {
            continue;
        }
        total_bytes = total_bytes.saturating_add(content.len());
        if total_bytes > MAX_ENHANCE_OUTPUT_BYTES {
            continue;
        }
        let (clean, report) = redactor.redact_text(&content);
        out_redactions += report.redacted_count;
        merged.insert(fname, clean);
        valid_count += 1;
    }
    (merged, out_redactions)
}

pub(super) fn parse_llm_enhance_json(raw: &str) -> Result<LlmEnhanceJson, ApplicationError> {
    serde_json::from_str(strip_json_fences(raw)).map_err(|err| {
        ApplicationError::Ai(p2a_ai::AiError::InvalidInput {
            code: "AI_ENHANCE_INVALID_JSON",
            message: format!("enhance response was not valid JSON: {err}"),
        })
    })
}

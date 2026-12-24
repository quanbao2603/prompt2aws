//! Pure specification analyzer, admission limits, and deterministic Markdown/paragraph chunker (`B7-0`).

use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{ai_error_codes, AiError};

pub const MAX_INPUT_CHARS: usize = 200_000;
pub const MAX_INPUT_BYTES: usize = 1_048_576;
pub const MAX_SECTIONS: usize = 512;
pub const MAX_SECTION_BYTES: usize = 32 * 1024;
pub const STANDARD_MAX_CHARS: usize = 1_500;
pub const STANDARD_MAX_SECTIONS: usize = 2;
pub const LONG_MAX_CHARS: usize = 10_000;
pub const LONG_MAX_SECTIONS: usize = 8;
pub const STANDARD_HINT_LIMIT: usize = 24;
pub const LONG_HINT_LIMIT: usize = 64;
pub const ULTRA_LONG_HINT_LIMIT: usize = 96;
pub const ULTRA_LONG_MAX_HINT_LIMIT: usize = 128;
pub const LONG_SPEC_DEFAULT_OUTPUT_TOKENS: u32 = 16_384;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LongSpecMode {
    #[default]
    Auto,
    Standard,
    SinglePage,
    MultiPage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecTier {
    Standard,
    Long,
    UltraLong,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecSection {
    pub index: usize,
    pub heading: String,
    pub level: u8,
    pub byte_start: usize,
    pub byte_end: usize,
    pub char_count: usize,
}

impl SpecSection {
    pub fn slice<'a>(&self, prompt: &'a str) -> &'a str {
        prompt.get(self.byte_start..self.byte_end).unwrap_or("")
    }

    pub fn byte_len(&self) -> usize {
        self.byte_end.saturating_sub(self.byte_start)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecAnalysis {
    pub tier: SpecTier,
    pub utf8_bytes: usize,
    pub char_count: usize,
    pub estimated_tokens: u32,
    pub source_sha256: String,
    pub sections: Vec<SpecSection>,
}

impl SpecAnalysis {
    pub fn recommended_max_hints(&self) -> usize {
        match self.tier {
            SpecTier::Standard => STANDARD_HINT_LIMIT,
            SpecTier::Long => LONG_HINT_LIMIT,
            SpecTier::UltraLong if self.sections.len() > 16 || self.char_count > 30_000 => {
                ULTRA_LONG_MAX_HINT_LIMIT
            }
            SpecTier::UltraLong => ULTRA_LONG_HINT_LIMIT,
        }
    }
}

fn too_large(message: String) -> AiError {
    AiError::InvalidInput {
        code: ai_error_codes::INPUT_TOO_LARGE,
        message,
    }
}

/// Validates hard input/control-char/section limits and classifies `prompt` deterministically.
/// NEVER silently truncates oversized prompts.
pub fn analyze_spec(prompt: &str) -> Result<SpecAnalysis, AiError> {
    if prompt.len() > MAX_INPUT_BYTES {
        return Err(too_large(format!(
            "prompt size {} bytes exceeds maximum {MAX_INPUT_BYTES} bytes",
            prompt.len()
        )));
    }
    if prompt.trim().is_empty() {
        return Err(AiError::InvalidInput {
            code: ai_error_codes::EMPTY_PROMPT,
            message: "prompt must not be empty".to_string(),
        });
    }
    let mut char_count = 0usize;
    for ch in prompt.chars() {
        if ch.is_control() && !matches!(ch, '\n' | '\r' | '\t') {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::INVALID_CONFIG,
                message: format!(
                    "prompt contains disallowed control character U+{:04X}",
                    u32::from(ch)
                ),
            });
        }
        char_count += 1;
        if char_count > MAX_INPUT_CHARS {
            return Err(too_large(format!(
                "prompt length exceeds maximum {MAX_INPUT_CHARS} Unicode chars"
            )));
        }
    }

    let sections = split_spec_sections(prompt)?;
    let tier = if char_count < STANDARD_MAX_CHARS && sections.len() <= STANDARD_MAX_SECTIONS {
        SpecTier::Standard
    } else if char_count > LONG_MAX_CHARS || sections.len() > LONG_MAX_SECTIONS {
        SpecTier::UltraLong
    } else {
        SpecTier::Long
    };
    let (redacted, _) = Redactor::new().redact_text(prompt);
    let source_sha256 = hex::encode(Sha256::digest(redacted.as_bytes()));
    let estimated_tokens =
        u32::try_from((prompt.len() / 3).max(char_count / 2).max(1)).unwrap_or(u32::MAX);

    Ok(SpecAnalysis {
        tier,
        utf8_bytes: prompt.len(),
        char_count,
        estimated_tokens,
        source_sha256,
        sections,
    })
}

pub fn validate_mode_admission(analysis: &SpecAnalysis, mode: LongSpecMode) -> Result<(), AiError> {
    if mode == LongSpecMode::Standard && analysis.tier != SpecTier::Standard {
        return Err(AiError::InvalidInput {
            code: ai_error_codes::MODE_BUDGET_EXCEEDED,
            message: format!(
                "standard mode cannot process {:?} prompt ({} chars, {} sections); use auto, single_page, or multi_page",
                analysis.tier, analysis.char_count, analysis.sections.len()
            ),
        });
    }
    Ok(())
}

fn split_spec_sections(prompt: &str) -> Result<Vec<SpecSection>, AiError> {
    let heading_sections = split_by_markdown_headings(prompt);
    let raw_sections =
        if heading_sections.len() > 1 || heading_sections.first().is_some_and(|s| s.level > 0) {
            heading_sections
        } else {
            split_by_paragraphs(prompt)
        };
    if raw_sections.len() > MAX_SECTIONS {
        return Err(too_large(format!(
            "prompt section count {} exceeds maximum {MAX_SECTIONS}",
            raw_sections.len()
        )));
    }
    for sec in &raw_sections {
        if sec.byte_len() > MAX_SECTION_BYTES {
            return Err(too_large(format!(
                "section {} ('{}') size {} bytes exceeds maximum {MAX_SECTION_BYTES} bytes",
                sec.index + 1,
                sec.heading,
                sec.byte_len()
            )));
        }
    }
    Ok(raw_sections)
}

fn split_by_markdown_headings(prompt: &str) -> Vec<SpecSection> {
    let (mut markers, mut offset, mut in_fence) = (Vec::new(), 0usize, false);
    for raw_line in prompt.split_inclusive('\n') {
        let trimmed = raw_line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence {
            if let Some((lvl, title)) = parse_heading_line(trimmed) {
                markers.push((offset, lvl, title));
            }
        }
        offset += raw_line.len();
    }
    if markers.is_empty() {
        return Vec::new();
    }
    let mut sections = Vec::new();
    if markers[0].0 > 0 && !prompt[..markers[0].0].trim().is_empty() {
        push_sec(
            prompt,
            &mut sections,
            "Preamble".to_string(),
            0,
            0,
            markers[0].0,
        );
    }
    for idx in 0..markers.len() {
        let end = markers.get(idx + 1).map_or(prompt.len(), |m| m.0);
        push_sec(
            prompt,
            &mut sections,
            markers[idx].2.clone(),
            markers[idx].1,
            markers[idx].0,
            end,
        );
    }
    sections
}

fn parse_heading_line(trimmed: &str) -> Option<(u8, String)> {
    let level = if trimmed.starts_with("### ") {
        3
    } else if trimmed.starts_with("## ") {
        2
    } else if trimmed.starts_with("# ") {
        1
    } else {
        return None;
    };
    let title = trimmed[usize::from(level) + 1..].trim();
    (!title.is_empty()).then(|| (level, title.chars().take(80).collect()))
}

fn split_by_paragraphs(prompt: &str) -> Vec<SpecSection> {
    let (mut sections, mut start, mut offset, mut prev_blank) = (Vec::new(), 0usize, 0usize, false);
    for raw_line in prompt.split_inclusive('\n') {
        let is_blank = raw_line.trim().is_empty();
        if is_blank && !prev_blank && offset > start && !prompt[start..offset].trim().is_empty() {
            let label = format!("Section {}", sections.len() + 1);
            push_sec(prompt, &mut sections, label, 0, start, offset);
            start = offset + raw_line.len();
        } else if is_blank {
            start = offset + raw_line.len();
        }
        prev_blank = is_blank;
        offset += raw_line.len();
    }
    if start < prompt.len() && !prompt[start..].trim().is_empty() {
        let label = format!("Section {}", sections.len() + 1);
        push_sec(prompt, &mut sections, label, 0, start, prompt.len());
    }
    if sections.is_empty() {
        push_sec(
            prompt,
            &mut sections,
            "Section 1".to_string(),
            0,
            0,
            prompt.len(),
        );
    }
    sections
}

fn push_sec(
    prompt: &str,
    out: &mut Vec<SpecSection>,
    heading: String,
    level: u8,
    byte_start: usize,
    byte_end: usize,
) {
    let char_count = prompt
        .get(byte_start..byte_end)
        .unwrap_or("")
        .chars()
        .count();
    out.push(SpecSection {
        index: out.len(),
        heading,
        level,
        byte_start,
        byte_end,
        char_count,
    });
}

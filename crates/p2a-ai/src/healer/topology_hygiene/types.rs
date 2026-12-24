//! Typed contracts, error types, and bounded redacted reporting for conservative AI topology hygiene.

use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Version identifier of the conservative AI hygiene rule set.
pub const HYGIENE_RULE_VERSION: &str = "p2a-hygiene/1";

/// Maximum number of applied change entries retained in a [`NormalizationReport`].
pub const MAX_HYGIENE_APPLIED: usize = 256;

/// Maximum number of diagnostic entries retained in a [`NormalizationReport`].
pub const MAX_HYGIENE_DIAGNOSTICS: usize = 256;

/// Maximum Unicode scalar characters for any single text field inside [`NormalizationReport`].
pub const MAX_HYGIENE_TEXT_SCALARS: usize = 240;

/// Maximum Unicode scalar characters for an AI-owned edge label before Rule 4 consideration.
pub const MAX_EDGE_LABEL_SCALARS: usize = p2a_validator::quality_targets::EDGE_LABEL_MAX_CHARS;

/// Typed errors returned by [`super::normalize_ai_topology_patch`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HygieneError {
    #[error("[HYGIENE_PAGE_NOT_FOUND] target page '{page_id}' not found in base document")]
    PageNotFound { page_id: String },

    #[error("[HYGIENE_TARGET_PAGE_MISMATCH] patch targets '{actual}', expected '{expected}'")]
    TargetPageMismatch { expected: String, actual: String },

    #[error("[HYGIENE_INVALID_INPUT] {message}")]
    InvalidInput { message: String },
}

impl HygieneError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::PageNotFound { .. } => "HYGIENE_PAGE_NOT_FOUND",
            Self::TargetPageMismatch { .. } => "HYGIENE_TARGET_PAGE_MISMATCH",
            Self::InvalidInput { .. } => "HYGIENE_INVALID_INPUT",
        }
    }

    pub fn is_retryable(&self) -> bool {
        false
    }
}

/// Execution mode matrix controlling which conservative hygiene rules are active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HygieneMode {
    StandardGenerate,
    AutoTier,
    StagedSinglePage,
    StagedMultiPage,
    PatchEdit,
    VisionPass1,
    VisionPass2,
    FallbackReplacement,
    ManualOrImport,
}

impl HygieneMode {
    pub fn is_noop(self) -> bool {
        matches!(self, Self::ManualOrImport)
    }

    pub fn allows_boundary_creation(self) -> bool {
        matches!(
            self,
            Self::StandardGenerate
                | Self::AutoTier
                | Self::StagedSinglePage
                | Self::StagedMultiPage
                | Self::FallbackReplacement
        )
    }

    pub fn allows_hierarchy_adopt(self) -> bool {
        !matches!(self, Self::VisionPass2 | Self::ManualOrImport)
    }

    pub fn is_vision_pass2(self) -> bool {
        matches!(self, Self::VisionPass2)
    }
}

/// Evidence-backed AWS boundary context extracted from specification text or explicit metadata.
///
/// Never fabricated when absent; ambiguous multi-region or multi-account evidence sets `ambiguous = true`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceBoundaryEvidence {
    #[serde(default)]
    pub has_cloud_evidence: bool,
    #[serde(default)]
    pub has_account_evidence: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
    #[serde(default)]
    pub has_region_evidence: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default)]
    pub ambiguous: bool,
}

impl SourceBoundaryEvidence {
    pub fn supports_region(&self) -> bool {
        !self.ambiguous && (self.has_region_evidence || self.region.is_some())
    }

    pub fn supports_account(&self) -> bool {
        !self.ambiguous
            && (self.has_account_evidence
                || self.account_id.is_some()
                || self.account_label.is_some())
    }
}

/// Caller context passed into [`super::normalize_ai_topology_patch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HygieneContext {
    pub mode: HygieneMode,
    pub peer_supports_edge_description: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_evidence: Option<SourceBoundaryEvidence>,
}

impl Default for HygieneContext {
    fn default() -> Self {
        Self {
            mode: HygieneMode::StandardGenerate,
            peer_supports_edge_description: true,
            source_evidence: None,
        }
    }
}

/// Identifier for one of the 5 conservative AI hygiene rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HygieneRule {
    SafeAdopt,
    BoundaryCreation,
    EmptyContainerPrune,
    ShortEdgeLabel,
    DiagnosticOnly,
}

/// Single deterministic mutation applied by the conservative hygiene normalizer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HygieneChange {
    pub rule: HygieneRule,
    pub entity_id: String,
    pub reason: String,
    pub summary: String,
}

/// Non-mutating diagnostic recorded for skipped, ambiguous, or preserved items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HygieneDiagnostic {
    pub code: String,
    pub rule: HygieneRule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    pub message: String,
}

/// Bounded, secret-redacted report surfaced on AI proposal previews before approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizationReport {
    pub rule_version: String,
    pub mode: HygieneMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied: Vec<HygieneChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<HygieneDiagnostic>,
    #[serde(default)]
    pub redacted_count: usize,
    #[serde(default)]
    pub truncated: bool,
}

impl NormalizationReport {
    pub fn new(mode: HygieneMode) -> Self {
        Self {
            rule_version: HYGIENE_RULE_VERSION.to_string(),
            mode,
            applied: Vec::new(),
            diagnostics: Vec::new(),
            redacted_count: 0,
            truncated: false,
        }
    }

    pub fn push_change(
        &mut self,
        redactor: &Redactor,
        rule: HygieneRule,
        entity_id: &str,
        reason: &str,
        summary: &str,
    ) {
        if self.applied.len() >= MAX_HYGIENE_APPLIED {
            self.truncated = true;
            return;
        }
        let clean_id = self.redact_and_bound(redactor, entity_id);
        let clean_reason = self.redact_and_bound(redactor, reason);
        let clean_summary = self.redact_and_bound(redactor, summary);
        self.applied.push(HygieneChange {
            rule,
            entity_id: clean_id,
            reason: clean_reason,
            summary: clean_summary,
        });
    }

    pub fn push_diagnostic(
        &mut self,
        redactor: &Redactor,
        code: &str,
        rule: HygieneRule,
        entity_id: Option<&str>,
        message: &str,
    ) {
        if self.diagnostics.len() >= MAX_HYGIENE_DIAGNOSTICS {
            self.truncated = true;
            return;
        }
        let clean_id = entity_id.map(|id| self.redact_and_bound(redactor, id));
        let clean_msg = self.redact_and_bound(redactor, message);
        self.diagnostics.push(HygieneDiagnostic {
            code: code.to_string(),
            rule,
            entity_id: clean_id,
            message: clean_msg,
        });
    }

    /// Merges another [`NormalizationReport`] into `self`, preserving bounded caps.
    pub fn merge_from(&mut self, other: Self) {
        self.redacted_count = self.redacted_count.saturating_add(other.redacted_count);
        if other.truncated {
            self.truncated = true;
        }
        for ch in other.applied {
            if self.applied.len() >= MAX_HYGIENE_APPLIED {
                self.truncated = true;
                break;
            }
            self.applied.push(ch);
        }
        for diag in other.diagnostics {
            if self.diagnostics.len() >= MAX_HYGIENE_DIAGNOSTICS {
                self.truncated = true;
                break;
            }
            self.diagnostics.push(diag);
        }
    }

    pub(super) fn record_redactions(&mut self, count: usize) {
        self.redacted_count = self.redacted_count.saturating_add(count);
    }

    fn redact_and_bound(&mut self, redactor: &Redactor, raw: &str) -> String {
        let (clean, rep) = redactor.redact_text(raw);
        self.redacted_count = self.redacted_count.saturating_add(rep.redacted_count);
        if clean.chars().count() <= MAX_HYGIENE_TEXT_SCALARS {
            return clean;
        }
        self.truncated = true;
        let head: String = clean
            .chars()
            .take(MAX_HYGIENE_TEXT_SCALARS.saturating_sub(1))
            .collect();
        format!("{head}…")
    }
}

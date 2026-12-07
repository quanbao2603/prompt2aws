//! Per-page retry budget constants, redacted pass history, and wire/empty-page helpers.

use p2a_schema::{ArchitectureDocument, TopologyPatch, ValidationIssue};
use p2a_security_core::{sanitize_untrusted_context, Redactor};

use crate::error::{ai_error_codes, AiError};
use crate::healer::{HygieneMode, SemanticHealConfig};
use crate::long_spec::analyzer::LongSpecMode;
use crate::long_spec::blueprint::ArchitectureBlueprint;

pub(super) const MAX_PAGE_PASSES: u8 = 3;

pub(super) fn resolve_planner_hygiene_mode(
    blueprint: &ArchitectureBlueprint,
    config: &SemanticHealConfig,
) -> HygieneMode {
    if blueprint.assumptions.iter().any(|a| a.contains("Fallback")) {
        return HygieneMode::FallbackReplacement;
    }
    match config.spec_mode {
        LongSpecMode::SinglePage => HygieneMode::StagedSinglePage,
        LongSpecMode::MultiPage => HygieneMode::StagedMultiPage,
        LongSpecMode::Auto => {
            if blueprint.pages.len() > 1 {
                HygieneMode::StagedMultiPage
            } else {
                HygieneMode::AutoTier
            }
        }
        LongSpecMode::Standard => HygieneMode::StandardGenerate,
    }
}

pub(super) fn wire_err(message: String) -> AiError {
    AiError::WireContract {
        code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
        message,
    }
}

pub(super) fn empty_page_issue(
    patch: &TopologyPatch,
    doc: &ArchitectureDocument,
    redactor: &Redactor,
) -> ValidationIssue {
    let (clean_sum, _) = redactor.redact_text(&patch.summary);
    let c = doc.pages.first().map_or(0, |p| p.topology.containers.len());
    ValidationIssue::error(
        "AI_EMPTY_PAGE_SYNTHESIS",
        "$.operations",
        format!(
            "0 nodes (ops={}, c={}, summary='{}'); emit add_container, add_node, and add_edge",
            patch.operations.len(),
            c,
            sanitize_untrusted_context(&clean_sum, 80),
        ),
    )
}

pub(super) struct PassHistoryRecorder {
    pub(super) redactor: Redactor,
    pub(super) entries: Vec<String>,
}

impl PassHistoryRecorder {
    pub(super) fn new() -> Self {
        Self {
            redactor: Redactor::new(),
            entries: Vec::new(),
        }
    }

    pub(super) fn push_single(
        &mut self,
        pass: u8,
        code: &str,
        path: &str,
        msg: String,
    ) -> Vec<ValidationIssue> {
        let issues = vec![ValidationIssue::error(code, path, msg)];
        self.push_issues(pass, code, &issues);
        issues
    }

    pub(super) fn push_issues(&mut self, pass: u8, err_code: &str, issues: &[ValidationIssue]) {
        let top: Vec<String> = issues
            .iter()
            .take(2)
            .map(|i| {
                let (clean, _) = self.redactor.redact_text(&i.message);
                format!(
                    "{}@{}: {}",
                    i.code,
                    i.path,
                    sanitize_untrusted_context(&clean, 160)
                )
            })
            .collect();
        self.entries.push(if top.is_empty() {
            format!("pass{pass}[{err_code}]")
        } else {
            format!("pass{pass}[{err_code}]: {}", top.join("; "))
        });
    }
}

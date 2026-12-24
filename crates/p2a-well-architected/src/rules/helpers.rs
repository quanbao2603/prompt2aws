//! Shared metadata parsing and deterministic finding-construction helpers.

use sha2::{Digest, Sha256};

use crate::model::{
    ArchitectureFinding, Confidence, FindingEvidence, FindingSeverity, FindingSource,
    FindingStatus, RemediationStep, RuleDefinition, WellArchitectedPillar,
};

pub(crate) use super::authority::builtin_rule_authority;
pub(crate) use super::az_classifier::resolved_node_az_count;
pub(crate) use crate::classifiers::*;
pub(crate) use crate::meta::*;
pub(crate) use crate::predicates::*;

/// Computes a deterministic finding ID from `(rule_id, sorted affected_ids)`.
pub fn make_finding_id(rule_id: &str, affected_ids: &[String]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(rule_id.as_bytes());
    hasher.update(b"|");
    let mut sorted = affected_ids.to_vec();
    sorted.sort();
    for id in &sorted {
        hasher.update(id.as_bytes());
        hasher.update(b",");
    }
    let hex_full = hex::encode(hasher.finalize());
    format!(
        "fnd_{}_{}",
        rule_id.to_ascii_lowercase().replace('-', "_"),
        &hex_full[..8]
    )
}

/// Concise builder payload to construct deterministic `ArchitectureFinding` entries.
pub(crate) struct FindingDraft {
    pub(crate) rule_id: &'static str,
    pub(crate) pillar: WellArchitectedPillar,
    pub(crate) severity: FindingSeverity,
    pub(crate) status: FindingStatus,
    pub(crate) affected_ids: Vec<String>,
    pub(crate) title: String,
    pub(crate) rationale: String,
    pub(crate) evidence: Vec<FindingEvidence>,
    pub(crate) remediation: Vec<RemediationStep>,
    pub(crate) confidence: Confidence,
}

impl FindingDraft {
    pub(crate) fn build(self, topo_fp: &str) -> ArchitectureFinding {
        let finding_id = make_finding_id(self.rule_id, &self.affected_ids);
        ArchitectureFinding {
            finding_id,
            rule_id: self.rule_id.to_string(),
            pillar: self.pillar,
            severity: self.severity,
            status: self.status,
            affected_ids: self.affected_ids,
            title: self.title,
            rationale: self.rationale,
            evidence: self.evidence,
            remediation: self.remediation,
            confidence: self.confidence,
            source_fingerprint: topo_fp.to_string(),
            rule_version: "1.0".to_string(),
            active_waiver_id: None,
            waiver_note: None,
            autofix_available: false,
            source: FindingSource::DesignTimeRule,
            rule_default_severity: None,
            authority: None,
        }
    }
}

pub(crate) fn rule_def(
    rule_id: &str,
    pillar: WellArchitectedPillar,
    default_severity: FindingSeverity,
    title: &str,
    description: &str,
    guardrail: bool,
) -> RuleDefinition {
    RuleDefinition {
        rule_id: rule_id.to_string(),
        version: "1.0".to_string(),
        pillar,
        default_severity,
        title: title.to_string(),
        description: description.to_string(),
        guardrail,
        authority: builtin_rule_authority(rule_id),
    }
}

/// Concise single-element finding descriptor (open or unknown) to keep rule files terse & readable.
pub(crate) struct SingleElementFinding<'a> {
    pub(crate) rule_id: &'static str,
    pub(crate) pillar: WellArchitectedPillar,
    pub(crate) severity: FindingSeverity,
    pub(crate) status: FindingStatus,
    pub(crate) confidence: Confidence,
    pub(crate) element_id: &'a str,
    pub(crate) title: String,
    pub(crate) rationale: &'a str,
    pub(crate) field: &'a str,
    pub(crate) observed: String,
    pub(crate) expected: &'a str,
    pub(crate) remediation_step: &'a str,
    pub(crate) iac_hint: Option<&'a str>,
}

impl SingleElementFinding<'_> {
    pub(crate) fn build(self, topo_fp: &str) -> ArchitectureFinding {
        FindingDraft {
            rule_id: self.rule_id,
            pillar: self.pillar,
            severity: self.severity,
            status: self.status,
            affected_ids: vec![self.element_id.to_string()],
            title: self.title,
            rationale: self.rationale.to_string(),
            evidence: vec![FindingEvidence {
                element_id: self.element_id.to_string(),
                field: self.field.to_string(),
                observed: self.observed,
                expected: self.expected.to_string(),
            }],
            remediation: vec![RemediationStep {
                step: self.remediation_step.to_string(),
                target_id: Some(self.element_id.to_string()),
                iac_hint: self.iac_hint.map(str::to_string),
            }],
            confidence: self.confidence,
        }
        .build(topo_fp)
    }
}

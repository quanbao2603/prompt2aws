//! Post-evaluation finding enrichment, waiver application, and summary rollup helpers.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{
    ArchitectureFinding, Confidence, FindingSeverity, FindingSource, FindingStatus, PolicyWaiver,
    ReviewOptions, ReviewSummary,
};
use crate::rules::helpers::make_finding_id;
use crate::rules::WellArchitectedRule;

pub(crate) fn append_not_applicable(
    rules: &[Box<dyn WellArchitectedRule>],
    triggered_rules: &BTreeSet<&'static str>,
    doc_id: &str,
    topo_fp: &str,
    findings: &mut Vec<ArchitectureFinding>,
) {
    for rule in rules {
        if triggered_rules.contains(rule.id()) {
            continue;
        }
        let def = rule.definition();
        let affected = vec![doc_id.to_string()];
        findings.push(ArchitectureFinding {
            finding_id: make_finding_id(&def.rule_id, &affected),
            rule_id: def.rule_id,
            pillar: def.pillar,
            severity: FindingSeverity::Info,
            status: FindingStatus::NotApplicable,
            affected_ids: affected,
            title: def.title,
            rationale: "Rule did not match applicable resources in this architecture.".to_string(),
            evidence: Vec::new(),
            remediation: Vec::new(),
            confidence: Confidence::High,
            source_fingerprint: topo_fp.to_string(),
            rule_version: def.version,
            active_waiver_id: None,
            waiver_note: None,
            autofix_available: false,
            source: FindingSource::DesignTimeRule,
            rule_default_severity: Some(def.default_severity),
            authority: def.authority,
        });
    }
}

pub(crate) fn apply_waivers(
    findings: &mut [ArchitectureFinding],
    options: &ReviewOptions,
) -> usize {
    let mut expired_waivers_count = 0usize;
    let waiver_map: BTreeMap<&str, &PolicyWaiver> = options
        .waivers
        .iter()
        .map(|w| (w.finding_id.as_str(), w))
        .collect();
    for f in findings {
        if let Some(w) = waiver_map.get(f.finding_id.as_str()) {
            if options.now_epoch_secs <= w.expires_at_epoch_secs {
                f.status = FindingStatus::Waived;
                f.active_waiver_id = Some(w.waiver_id.clone());
                f.waiver_note = Some(format!(
                    "Waived by {} (owner: {}, reason: {}) until {}",
                    w.approved_by, w.owner, w.reason, w.expires_at_epoch_secs
                ));
            } else {
                expired_waivers_count += 1;
                if matches!(
                    f.status,
                    FindingStatus::Waived | FindingStatus::Acknowledged
                ) {
                    f.status = FindingStatus::Open;
                }
                f.active_waiver_id = None;
                f.waiver_note = Some(format!(
                    "Waiver '{}' expired at {}; finding returned to {}",
                    w.waiver_id,
                    w.expires_at_epoch_secs,
                    f.status.as_str()
                ));
            }
        }
    }
    expired_waivers_count
}

pub(crate) fn build_summary(
    findings: &[ArchitectureFinding],
    guardrail_ids: &BTreeSet<String>,
    expired_waivers_count: usize,
) -> ReviewSummary {
    let mut summary = ReviewSummary {
        total_findings: findings.len(),
        expired_waivers_count,
        ..Default::default()
    };
    for f in findings {
        match f.status {
            FindingStatus::Open => summary.open_count += 1,
            FindingStatus::Unknown => summary.unknown_count += 1,
            FindingStatus::Waived => summary.waived_count += 1,
            FindingStatus::NotApplicable => summary.not_applicable_count += 1,
            FindingStatus::Acknowledged | FindingStatus::Resolved => {}
        }
        *summary
            .by_severity
            .entry(f.severity.as_str().to_string())
            .or_insert(0) += 1;
        *summary
            .by_pillar
            .entry(f.pillar.as_str().to_string())
            .or_insert(0) += 1;

        if guardrail_ids.contains(&f.rule_id)
            && matches!(f.status, FindingStatus::Open)
            && matches!(
                f.severity,
                FindingSeverity::Critical | FindingSeverity::High
            )
        {
            summary.blocking_guardrails += 1;
        }
    }
    summary
}

//! Pure reconciliation of official AWS governance observations with design-time findings.
use super::ArchitectureReviewBundle;
use p2a_ports::{
    LiveConfigComplianceItem, LiveGovernanceFinding, LiveGovernanceReport, LiveGovernanceSource,
};
use p2a_schema::{ArchitectureDocument, Node};
use p2a_well_architected::{
    ArchitectureFinding, ArchitectureReviewReport, Confidence, FindingSeverity, FindingSource,
    FindingStatus, RuleRegistry,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveGovernanceMatchConfidence {
    ExactArn,
    ExactResourceId,
    ExactMetadata,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LiveGovernanceNodeMatch {
    pub finding_id: String,
    pub node_id: String,
    pub confidence: LiveGovernanceMatchConfidence,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LiveGovernanceReviewBundle {
    pub offline: ArchitectureReviewBundle,
    pub live: LiveGovernanceReport,
    pub reconciled_review: ArchitectureReviewReport,
    pub node_matches: Vec<LiveGovernanceNodeMatch>,
    pub unmapped_findings: Vec<LiveGovernanceFinding>,
}
pub fn reconcile_review(
    doc: &ArchitectureDocument,
    offline: ArchitectureReviewBundle,
    live: LiveGovernanceReport,
) -> LiveGovernanceReviewBundle {
    let mut reconciled = offline.review.clone();
    let mut node_matches = Vec::new();
    for live_finding in &live.findings {
        let matches = matching_nodes(doc, live_finding);
        reconcile_live_finding(&mut reconciled.findings, live_finding, &matches);
        node_matches.extend(matches);
    }
    reconcile_compliant_config(&mut reconciled.findings, doc, &live.compliance_items);
    let mut report = reconciled;
    report.findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.rule_id.cmp(&b.rule_id))
            .then_with(|| a.finding_id.cmp(&b.finding_id))
    });
    report.summary = rebuild_summary(&report.findings, &report.summary);
    report.guardrail_passed = if report.strict_guardrails {
        report.summary.blocking_guardrails == 0
    } else {
        !report.findings.iter().any(|finding| {
            finding.status == FindingStatus::Open && finding.severity == FindingSeverity::Critical
        })
    };
    let unmapped_findings = live
        .findings
        .iter()
        .filter(|finding| {
            !node_matches
                .iter()
                .any(|matched| matched.finding_id == finding.finding_id)
        })
        .cloned()
        .collect();
    LiveGovernanceReviewBundle {
        offline,
        live,
        reconciled_review: report,
        node_matches,
        unmapped_findings,
    }
}
fn matching_nodes(
    doc: &ArchitectureDocument,
    live: &LiveGovernanceFinding,
) -> Vec<LiveGovernanceNodeMatch> {
    let Some(resource_id) = live.resource_id.as_deref() else {
        return Vec::new();
    };
    doc.pages
        .iter()
        .flat_map(|page| page.topology.nodes.iter())
        .filter_map(|node| {
            let confidence = node_match_confidence(node, resource_id)?;
            Some(LiveGovernanceNodeMatch {
                finding_id: live.finding_id.clone(),
                node_id: node.id.clone(),
                confidence,
            })
        })
        .collect()
}
fn node_match_confidence(node: &Node, resource_id: &str) -> Option<LiveGovernanceMatchConfidence> {
    if node.aws_ref.as_ref().and_then(|aws| aws.arn.as_deref()) == Some(resource_id) {
        return Some(LiveGovernanceMatchConfidence::ExactArn);
    }
    if node
        .aws_ref
        .as_ref()
        .and_then(|aws| aws.resource_id.as_deref())
        == Some(resource_id)
    {
        return Some(LiveGovernanceMatchConfidence::ExactResourceId);
    }
    node.metadata
        .values()
        .any(|value| value.as_str() == Some(resource_id))
        .then_some(LiveGovernanceMatchConfidence::ExactMetadata)
}
fn rebuild_summary(
    findings: &[ArchitectureFinding],
    previous: &p2a_well_architected::ReviewSummary,
) -> p2a_well_architected::ReviewSummary {
    let guardrail_ids: std::collections::BTreeSet<String> = RuleRegistry::default()
        .catalog()
        .into_iter()
        .filter(|definition| definition.guardrail)
        .map(|definition| definition.rule_id)
        .collect();
    let mut summary = p2a_well_architected::ReviewSummary {
        total_findings: findings.len(),
        expired_waivers_count: previous.expired_waivers_count,
        ..Default::default()
    };
    for finding in findings {
        match finding.status {
            FindingStatus::Open => summary.open_count += 1,
            FindingStatus::Unknown => summary.unknown_count += 1,
            FindingStatus::Waived => summary.waived_count += 1,
            FindingStatus::NotApplicable => summary.not_applicable_count += 1,
            FindingStatus::Acknowledged | FindingStatus::Resolved => {}
        }
        *summary
            .by_severity
            .entry(finding.severity.as_str().to_string())
            .or_insert(0) += 1;
        *summary
            .by_pillar
            .entry(finding.pillar.as_str().to_string())
            .or_insert(0) += 1;
        if guardrail_ids.contains(&finding.rule_id)
            && finding.status == FindingStatus::Open
            && matches!(
                finding.severity,
                FindingSeverity::Critical | FindingSeverity::High
            )
        {
            summary.blocking_guardrails += 1;
        }
    }
    summary
}
fn finding_source(source: LiveGovernanceSource) -> FindingSource {
    match source {
        LiveGovernanceSource::SecurityHub => FindingSource::AwsSecurityHub,
        LiveGovernanceSource::AwsConfig => FindingSource::AwsConfig,
        LiveGovernanceSource::WellArchitectedTool => FindingSource::AwsWellArchitectedTool,
    }
}
fn reconcile_live_finding(
    findings: &mut [ArchitectureFinding],
    live: &LiveGovernanceFinding,
    matches: &[LiveGovernanceNodeMatch],
) {
    let evidence = format!("Official AWS evidence: {}.", live.description);
    for finding in findings {
        let affected: Vec<_> = matches
            .iter()
            .filter(|matched| finding.affected_ids.contains(&matched.node_id))
            .collect();
        if affected.is_empty()
            || affected
                .iter()
                .all(|matched| matched.confidence == LiveGovernanceMatchConfidence::ExactMetadata)
        {
            continue;
        }
        let authority_matches = finding.authority.as_ref().is_some_and(|authority| {
            live.control_id.as_deref().is_some_and(|control| {
                authority.security_hub_control_id.as_deref() == Some(control)
            }) || live.config_rule_id.as_deref().is_some_and(|rule| {
                authority
                    .aws_config_rule_id
                    .as_deref()
                    .is_some_and(|expected| normalize_rule_id(expected) == normalize_rule_id(rule))
            })
        });
        if !authority_matches {
            continue;
        }
        finding.source = finding_source(live.source);
        finding.confidence = if affected.len() == 1
            && affected[0].confidence != LiveGovernanceMatchConfidence::ExactMetadata
        {
            Confidence::High
        } else {
            Confidence::Medium
        };
        apply_live_status(finding, &live.status, &live.severity);
        append_evidence_once(&mut finding.rationale, &evidence);
    }
}
fn reconcile_compliant_config(
    findings: &mut [ArchitectureFinding],
    doc: &ArchitectureDocument,
    items: &[LiveConfigComplianceItem],
) {
    for item in items.iter().filter(|item| {
        item.compliance_type.eq_ignore_ascii_case("COMPLIANT") && item.resource_id.is_some()
    }) {
        let Some(resource_id) = item.resource_id.as_deref() else {
            continue;
        };
        let matches = doc
            .pages
            .iter()
            .flat_map(|page| page.topology.nodes.iter())
            .filter(|node| {
                matches!(
                    node_match_confidence(node, resource_id),
                    Some(
                        LiveGovernanceMatchConfidence::ExactArn
                            | LiveGovernanceMatchConfidence::ExactResourceId
                    )
                )
            })
            .map(|node| node.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        for finding in findings.iter_mut().filter(|finding| {
            finding.status == FindingStatus::Unknown
                && finding.authority.as_ref().is_some_and(|authority| {
                    authority
                        .aws_config_rule_id
                        .as_deref()
                        .is_some_and(|expected| {
                            normalize_rule_id(expected) == normalize_rule_id(&item.config_rule_id)
                        })
                })
                && finding
                    .affected_ids
                    .iter()
                    .any(|id| matches.contains(id.as_str()))
        }) {
            finding.status = FindingStatus::Resolved;
            finding.source = FindingSource::AwsConfig;
            append_evidence_once(
                &mut finding.rationale,
                &format!(
                    "Official AWS evidence: AWS Config reports {} compliant.",
                    resource_id
                ),
            );
        }
    }
}
fn apply_live_status(finding: &mut ArchitectureFinding, status: &str, severity: &str) {
    if status.eq_ignore_ascii_case("COMPLIANT") || status.eq_ignore_ascii_case("PASSED") {
        finding.status = FindingStatus::Resolved;
    } else if status.eq_ignore_ascii_case("FAILED")
        || status.eq_ignore_ascii_case("NON_COMPLIANT")
        || status.eq_ignore_ascii_case("WARNING")
    {
        finding.status = FindingStatus::Open;
        if finding.severity == FindingSeverity::Unknown {
            finding.severity = finding
                .rule_default_severity
                .filter(|default| *default != FindingSeverity::Unknown)
                .or_else(|| mapped_severity(severity))
                .unwrap_or(FindingSeverity::Medium);
        }
    }
}
fn mapped_severity(severity: &str) -> Option<FindingSeverity> {
    match severity.to_ascii_uppercase().as_str() {
        "CRITICAL" => Some(FindingSeverity::Critical),
        "HIGH" => Some(FindingSeverity::High),
        "MEDIUM" => Some(FindingSeverity::Medium),
        "LOW" => Some(FindingSeverity::Low),
        _ => None,
    }
}
fn normalize_rule_id(rule: &str) -> String {
    let mut normalized = String::with_capacity(rule.len());
    let mut prev_dash = false;
    for ch in rule.chars() {
        if ch.is_ascii_alphanumeric() {
            normalized.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !normalized.is_empty() {
            normalized.push('-');
            prev_dash = true;
        }
    }
    while normalized.ends_with('-') {
        normalized.pop();
    }
    normalized
}
fn append_evidence_once(rationale: &mut String, evidence: &str) {
    if !rationale.contains(evidence) {
        if !rationale.is_empty() {
            rationale.push(' ');
        }
        rationale.push_str(evidence);
    }
}
#[cfg(test)]
#[allow(clippy::expect_used)]
#[path = "live_reconcile_tests.rs"]
mod tests;

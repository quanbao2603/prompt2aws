//! Pure reconciliation of official AWS governance observations with design-time findings.

use p2a_ports::{LiveGovernanceFinding, LiveGovernanceReport, LiveGovernanceSource};
use p2a_schema::{ArchitectureDocument, Node};
use p2a_well_architected::{
    ArchitectureFinding, ArchitectureReviewReport, Confidence, FindingSeverity, FindingSource,
    FindingStatus, RuleRegistry,
};

use super::ArchitectureReviewBundle;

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
        for finding in &mut reconciled.findings {
            let affected_matches: Vec<_> = matches
                .iter()
                .filter(|matched| finding.affected_ids.contains(&matched.node_id))
                .collect();
            if affected_matches.is_empty()
                || affected_matches.iter().all(|matched| {
                    matched.confidence == LiveGovernanceMatchConfidence::ExactMetadata
                })
            {
                continue;
            }
            let authority_matches = finding.authority.as_ref().is_some_and(|authority| {
                live_finding.control_id.as_deref().is_some_and(|control| {
                    authority.security_hub_control_id.as_deref() == Some(control)
                }) || live_finding
                    .config_rule_id
                    .as_deref()
                    .is_some_and(|rule| authority.aws_config_rule_id.as_deref() == Some(rule))
            });
            if !authority_matches {
                continue;
            }
            finding.source = finding_source(live_finding.source);
            finding.confidence = if affected_matches.len() == 1
                && affected_matches[0].confidence != LiveGovernanceMatchConfidence::ExactMetadata
            {
                Confidence::High
            } else {
                Confidence::Medium
            };
            if live_finding.status.eq_ignore_ascii_case("COMPLIANT") {
                finding.status = FindingStatus::Resolved;
            } else if live_finding.status.eq_ignore_ascii_case("FAILED")
                || live_finding.status.eq_ignore_ascii_case("NON_COMPLIANT")
            {
                finding.status = FindingStatus::Open;
            }
            finding.rationale = format!(
                "{} Official AWS evidence: {}.",
                finding.rationale, live_finding.description
            );
        }
        node_matches.extend(matches);
    }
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

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use p2a_ports::{LiveGovernanceFinding, LiveGovernanceSource};
    use p2a_schema::{parse_yaml, AwsRefSource, AwsResourceRef};

    fn finding(resource_id: &str) -> LiveGovernanceFinding {
        LiveGovernanceFinding {
            source: LiveGovernanceSource::AwsConfig,
            finding_id: "config:finding".to_string(),
            control_id: None,
            config_rule_id: Some("s3-bucket-public-read-prohibited".to_string()),
            title: "Config finding".to_string(),
            description: "AWS reported a non-compliant resource".to_string(),
            severity: "HIGH".to_string(),
            status: "NON_COMPLIANT".to_string(),
            resource_id: Some(resource_id.to_string()),
            resource_type: Some("AWS::S3::Bucket".to_string()),
            remediation_url: None,
        }
    }

    #[test]
    fn matches_arn_before_resource_id_and_metadata() {
        let mut doc = parse_yaml(include_str!(
            "../../../../fixtures/schema/serverless_incident_remediation.p2a.yaml"
        ))
        .expect("fixture parses");
        let node = doc.pages[0]
            .topology
            .nodes
            .iter_mut()
            .find(|node| node.id == "demo_lambda")
            .expect("fixture node");
        node.aws_ref = Some(AwsResourceRef {
            arn: Some("arn:aws:lambda:us-east-1:123:function:demo".to_string()),
            resource_id: Some("demo".to_string()),
            region: Some("us-east-1".to_string()),
            source: AwsRefSource::Manual,
        });
        let matches = matching_nodes(&doc, &finding("arn:aws:lambda:us-east-1:123:function:demo"));
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].node_id, "demo_lambda");
        assert_eq!(
            matches[0].confidence,
            LiveGovernanceMatchConfidence::ExactArn
        );
    }

    #[test]
    fn reports_unmapped_resource_without_inference() {
        let doc = parse_yaml(include_str!(
            "../../../../fixtures/schema/serverless_incident_remediation.p2a.yaml"
        ))
        .expect("fixture parses");
        assert!(matching_nodes(&doc, &finding("bucket-not-in-document")).is_empty());
    }
}

//! Pure canonical SARIF 2.1.0 report builder (`p2a-export`).
//!
//! Converts AWS Well-Architected [`ArchitectureReviewReport`] values (single-file or batch
//! multi-file scans) into deterministic, secret-redacted SARIF 2.1.0 structs and JSON without
//! touching the filesystem, network, clock, or PNG rasterizer (`--no-default-features` pure).

mod model;

use std::collections::{BTreeMap, BTreeSet};

use p2a_security_core::Redactor;
use p2a_well_architected::{
    is_safe_aws_doc_url, ArchitectureFinding, ArchitectureReviewReport, FindingStatus,
};
use serde_json::{json, Value};

pub use model::{
    sarif_level, sarif_result_kind, SarifArtifactLocation, SarifBatchItem, SarifBatchReview,
    SarifBudgetSummary, SarifDefaultConfiguration, SarifDriver, SarifLevel, SarifLocation,
    SarifLogicalLocation, SarifPhysicalLocation, SarifReport, SarifResult, SarifResultKind,
    SarifResultProperties, SarifReviewInput, SarifRule, SarifRuleProperties, SarifRun,
    SarifSuppression, SarifSuppressionProperties, SarifText, SarifTool,
    SARIF_BATCH_READ_ERROR_RULE_ID, SARIF_SCHEMA_URI, SARIF_TOOL_NAME, SARIF_VERSION,
};

/// Formats a canonical document-scoped artifact URI (`doc://<document_id>`).
pub fn doc_artifact_uri(document_id: &str) -> String {
    format!("doc://{document_id}")
}

/// Normalizes a relative path string into a slash-separated traversal-free SARIF URI.
pub fn sanitize_relative_artifact_uri(raw: &str, fallback_filename: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./").trim_start_matches('/');
    if !trimmed.is_empty() && !trimmed.split('/').any(|seg| seg == "..") {
        trimmed.to_string()
    } else if !fallback_filename.trim().is_empty() {
        fallback_filename.trim().to_string()
    } else {
        "architecture.p2a.yaml".to_string()
    }
}

fn display_severity(finding: &ArchitectureFinding) -> p2a_well_architected::FindingSeverity {
    if finding.status == FindingStatus::Unknown {
        finding.rule_default_severity.unwrap_or(finding.severity)
    } else {
        finding.severity
    }
}

fn append_review_results(
    review: &ArchitectureReviewReport,
    artifact_uri: &str,
    redactor: &Redactor,
    rules_by_id: &mut BTreeMap<String, SarifRule>,
    results: &mut Vec<SarifResult>,
) {
    let mut sorted_findings: Vec<&ArchitectureFinding> = review.findings.iter().collect();
    sorted_findings.sort_by(|a, b| {
        display_severity(a)
            .cmp(&display_severity(b))
            .then_with(|| a.rule_id.cmp(&b.rule_id))
            .then_with(|| a.finding_id.cmp(&b.finding_id))
    });

    for f in sorted_findings {
        let resolved_severity = display_severity(f);
        let level = sarif_level(resolved_severity);
        let (title_clean, _) = redactor.redact_text(&f.title);
        let (rationale_clean, _) = redactor.redact_text(&f.rationale);

        let help_uri = f
            .authority
            .as_ref()
            .filter(|authority| is_safe_aws_doc_url(&authority.aws_doc_url))
            .map(|authority| authority.aws_doc_url.clone());
        let rule_entry = rules_by_id
            .entry(f.rule_id.clone())
            .or_insert_with(|| SarifRule {
                id: f.rule_id.clone(),
                name: title_clean.clone(),
                short_description: SarifText {
                    text: title_clean.clone(),
                },
                full_description: Some(SarifText {
                    text: rationale_clean.clone(),
                }),
                help_uri: help_uri.clone(),
                default_configuration: SarifDefaultConfiguration { level },
                properties: SarifRuleProperties {
                    pillar: f.pillar.as_str().to_string(),
                    severity: resolved_severity.as_str().to_string(),
                    rule_version: Some(f.rule_version.clone()),
                    aws_authority: f.authority.clone(),
                },
            });
        if rule_entry.help_uri.is_none() {
            rule_entry.help_uri = help_uri;
        }
        if rule_entry.properties.aws_authority.is_none() {
            rule_entry.properties.aws_authority = f.authority.clone();
        }

        let logical_locations: Vec<SarifLogicalLocation> = if f.affected_ids.is_empty() {
            vec![SarifLogicalLocation {
                fully_qualified_name: review.document_id.clone(),
                kind: "architecture-document".to_string(),
            }]
        } else {
            let unique_sorted: BTreeSet<&str> = f.affected_ids.iter().map(String::as_str).collect();
            unique_sorted
                .into_iter()
                .map(|id| SarifLogicalLocation {
                    fully_qualified_name: id.to_string(),
                    kind: "aws-resource".to_string(),
                })
                .collect()
        };

        let suppressions = if f.status == FindingStatus::Waived {
            let justification = f
                .waiver_note
                .as_deref()
                .map(|note| redactor.redact_text(note).0)
                .unwrap_or_else(|| "Waived by policy waiver".to_string());
            vec![SarifSuppression {
                kind: "external".to_string(),
                status: "accepted".to_string(),
                justification,
                properties: f.active_waiver_id.as_ref().map(|waiver_id| {
                    SarifSuppressionProperties {
                        waiver_id: waiver_id.clone(),
                    }
                }),
            }]
        } else {
            Vec::new()
        };

        results.push(SarifResult {
            rule_id: f.rule_id.clone(),
            level,
            kind: sarif_result_kind(f.status),
            message: SarifText {
                text: format!("[{}] {}: {}", f.finding_id, title_clean, rationale_clean),
            },
            locations: vec![SarifLocation {
                physical_location: SarifPhysicalLocation {
                    artifact_location: SarifArtifactLocation {
                        uri: artifact_uri.to_string(),
                    },
                },
                logical_locations,
            }],
            properties: SarifResultProperties {
                finding_id: Some(f.finding_id.clone()),
                status: f.status.as_str().to_string(),
                pillar: Some(f.pillar.as_str().to_string()),
                severity: resolved_severity.as_str().to_string(),
                autofix_available: Some(f.autofix_available),
                active_waiver_id: f.active_waiver_id.clone(),
                batch_read_error: None,
                rule_default_severity: f
                    .rule_default_severity
                    .map(|severity| severity.as_str().to_string()),
                source: Some(f.source),
            },
            suppressions,
        });
    }
}

fn append_read_error_result(
    artifact_uri: &str,
    error_message: &str,
    redactor: &Redactor,
    rules_by_id: &mut BTreeMap<String, SarifRule>,
    results: &mut Vec<SarifResult>,
) {
    rules_by_id
        .entry(SARIF_BATCH_READ_ERROR_RULE_ID.to_string())
        .or_insert_with(|| SarifRule {
            id: SARIF_BATCH_READ_ERROR_RULE_ID.to_string(),
            name: "Batch Document Read or Parse Failure".to_string(),
            short_description: SarifText {
                text: "Document could not be read or parsed during batch scan".to_string(),
            },
            full_description: None,
            help_uri: None,
            default_configuration: SarifDefaultConfiguration {
                level: SarifLevel::Error,
            },
            properties: SarifRuleProperties {
                pillar: "operational_excellence".to_string(),
                severity: "high".to_string(),
                rule_version: None,
                aws_authority: None,
            },
        });

    let (cleaned_err, _) = redactor.redact_text(error_message);
    results.push(SarifResult {
        rule_id: SARIF_BATCH_READ_ERROR_RULE_ID.to_string(),
        level: SarifLevel::Error,
        kind: SarifResultKind::Fail,
        message: SarifText { text: cleaned_err },
        locations: vec![SarifLocation {
            physical_location: SarifPhysicalLocation {
                artifact_location: SarifArtifactLocation {
                    uri: artifact_uri.to_string(),
                },
            },
            logical_locations: Vec::new(),
        }],
        properties: SarifResultProperties {
            finding_id: None,
            status: "open".to_string(),
            pillar: None,
            severity: "high".to_string(),
            autofix_available: None,
            active_waiver_id: None,
            batch_read_error: Some(true),
            rule_default_severity: None,
            source: None,
        },
        suppressions: Vec::new(),
    });
}

fn wrap_sarif_run(
    rules_by_id: BTreeMap<String, SarifRule>,
    results: Vec<SarifResult>,
    properties: BTreeMap<String, Value>,
) -> SarifReport {
    SarifReport {
        schema: SARIF_SCHEMA_URI.to_string(),
        version: SARIF_VERSION.to_string(),
        runs: vec![SarifRun {
            tool: SarifTool {
                driver: SarifDriver {
                    name: SARIF_TOOL_NAME.to_string(),
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    information_uri: env!("CARGO_PKG_REPOSITORY").to_string(),
                    rules: rules_by_id.into_values().collect(),
                },
            },
            results,
            properties,
        }],
    }
}

/// Builds a canonical SARIF 2.1.0 report directly from a Well-Architected [`ArchitectureReviewReport`].
pub fn build_sarif_report(review: &ArchitectureReviewReport, artifact_uri: &str) -> SarifReport {
    build_sarif_report_with_budget(&SarifReviewInput::new(review, artifact_uri))
}

/// Builds a single-document SARIF 2.1.0 report preserving optional budget evaluation metadata.
pub fn build_sarif_report_with_budget(input: &SarifReviewInput<'_>) -> SarifReport {
    let redactor = Redactor::new();
    let mut rules_by_id = BTreeMap::new();
    let mut results = Vec::new();
    append_review_results(
        input.review,
        input.artifact_uri,
        &redactor,
        &mut rules_by_id,
        &mut results,
    );

    let mut properties = BTreeMap::new();
    properties.insert("document_id".to_string(), json!(input.review.document_id));
    properties.insert(
        "document_revision".to_string(),
        json!(input.review.document_revision),
    );
    properties.insert("ruleset_hash".to_string(), json!(input.review.ruleset_hash));
    properties.insert(
        "guardrail_passed".to_string(),
        json!(input.review.guardrail_passed),
    );
    properties.insert(
        "waived_count".to_string(),
        json!(input.review.summary.waived_count),
    );
    properties.insert(
        "expired_waivers_count".to_string(),
        json!(input.review.summary.expired_waivers_count),
    );
    if let Some(budget) = &input.budget {
        let eff_budget = budget
            .effective_monthly_budget_usd
            .filter(|v| v.is_finite())
            .map(Value::from)
            .unwrap_or(Value::Null);
        properties.insert("effective_monthly_budget_usd".to_string(), eff_budget);
        properties.insert("estimate_status".to_string(), json!(budget.estimate_status));
        properties.insert(
            "monthly_budget_estimate_enforced".to_string(),
            json!(budget.monthly_budget_estimate_enforced),
        );
        properties.insert(
            "monthly_budget_enforced".to_string(),
            json!(budget.monthly_budget_enforced),
        );
        if let Some(eval) = &budget.budget_evaluation {
            properties.insert("budget_evaluation".to_string(), eval.clone());
        }
    }

    wrap_sarif_run(rules_by_id, results, properties)
}

/// Builds a deterministic batch/multi-file SARIF 2.1.0 report across scanned artifacts and read errors.
pub fn build_batch_sarif_report(
    items: &[SarifBatchItem<'_>],
    monthly_budget_enforced: bool,
) -> SarifReport {
    let redactor = Redactor::new();
    let mut sorted_items: Vec<&SarifBatchItem<'_>> = items.iter().collect();
    sorted_items.sort_by(|a, b| a.artifact_uri.cmp(b.artifact_uri));

    let mut rules_by_id = BTreeMap::new();
    let mut results = Vec::new();
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut waived_count = 0usize;
    let mut expired_waivers_count = 0usize;
    let mut all_guardrails_passed = true;
    let mut budget_evaluations = Vec::new();

    for item in sorted_items {
        match &item.outcome {
            Ok(entry) => {
                succeeded += 1;
                waived_count += entry.review.summary.waived_count;
                expired_waivers_count += entry.review.summary.expired_waivers_count;
                if !entry.review.guardrail_passed {
                    all_guardrails_passed = false;
                }
                if let Some(eval) = entry
                    .budget
                    .as_ref()
                    .and_then(|b| b.budget_evaluation.as_ref())
                {
                    budget_evaluations.push(json!({
                        "artifact_uri": item.artifact_uri,
                        "budget_evaluation": eval,
                    }));
                }
                append_review_results(
                    entry.review,
                    item.artifact_uri,
                    &redactor,
                    &mut rules_by_id,
                    &mut results,
                );
            }
            Err(err_msg) => {
                failed += 1;
                all_guardrails_passed = false;
                append_read_error_result(
                    item.artifact_uri,
                    err_msg,
                    &redactor,
                    &mut rules_by_id,
                    &mut results,
                );
            }
        }
    }

    let mut properties = BTreeMap::new();
    properties.insert("mode".to_string(), json!("batch_dir"));
    properties.insert("files_scanned".to_string(), json!(items.len()));
    properties.insert("files_succeeded".to_string(), json!(succeeded));
    properties.insert("files_failed".to_string(), json!(failed));
    properties.insert("guardrail_passed".to_string(), json!(all_guardrails_passed));
    properties.insert("waived_count".to_string(), json!(waived_count));
    properties.insert(
        "expired_waivers_count".to_string(),
        json!(expired_waivers_count),
    );
    properties.insert(
        "monthly_budget_enforced".to_string(),
        json!(monthly_budget_enforced),
    );
    properties.insert(
        "budget_evaluations".to_string(),
        Value::Array(budget_evaluations),
    );

    wrap_sarif_run(rules_by_id, results, properties)
}

#[cfg(test)]
mod tests {
    use p2a_well_architected::{FindingSeverity, FindingStatus};

    use super::*;

    #[test]
    fn maps_severities_statuses_and_artifact_uris_deterministically() {
        assert_eq!(sarif_level(FindingSeverity::Critical), SarifLevel::Error);
        assert_eq!(sarif_level(FindingSeverity::High), SarifLevel::Error);
        assert_eq!(sarif_level(FindingSeverity::Medium), SarifLevel::Warning);
        assert_eq!(sarif_level(FindingSeverity::Low), SarifLevel::Note);
        assert_eq!(sarif_level(FindingSeverity::Info), SarifLevel::Note);
        assert_eq!(sarif_level(FindingSeverity::Unknown), SarifLevel::Note);

        assert_eq!(
            sarif_result_kind(FindingStatus::Open),
            SarifResultKind::Fail
        );
        assert_eq!(
            sarif_result_kind(FindingStatus::Resolved),
            SarifResultKind::Pass
        );
        assert_eq!(
            sarif_result_kind(FindingStatus::NotApplicable),
            SarifResultKind::NotApplicable
        );
        assert_eq!(
            sarif_result_kind(FindingStatus::Waived),
            SarifResultKind::Review
        );
        assert_eq!(
            sarif_result_kind(FindingStatus::Acknowledged),
            SarifResultKind::Review
        );
        assert_eq!(
            sarif_result_kind(FindingStatus::Unknown),
            SarifResultKind::Review
        );

        assert_eq!(doc_artifact_uri("arch-1"), "doc://arch-1");
        assert_eq!(
            sanitize_relative_artifact_uri(".\\infra\\prod.p2a.yaml", "fallback.yaml"),
            "infra/prod.p2a.yaml"
        );
        assert_eq!(
            sanitize_relative_artifact_uri("../secret/prod.p2a.yaml", "prod.p2a.yaml"),
            "prod.p2a.yaml"
        );
    }
}

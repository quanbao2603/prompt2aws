//! SARIF 2.1.0 report builder with redacted findings, `suppressions`, and batch merging (`CLI-5`, `C1-4`, `C2-3`).

use std::collections::BTreeMap;
use std::path::Path;

use p2a_application::{redact_chat_text, ArchitectureReviewBundle};

use crate::commands::input::InputTarget;

fn sarif_level(severity: &str) -> &'static str {
    match severity {
        "critical" | "high" => "error",
        "medium" => "warning",
        _ => "note",
    }
}

fn normalize_rel_sarif_path(path: &Path) -> String {
    let raw = if path.is_relative() {
        path.to_string_lossy().replace('\\', "/")
    } else if let Ok(cwd) = std::env::current_dir() {
        let canon_cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
        let canon_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Ok(rel) = canon_path.strip_prefix(&canon_cwd) {
            rel.to_string_lossy().replace('\\', "/")
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    let trimmed = raw.trim_start_matches("./").trim_start_matches('/');
    if !trimmed.is_empty() && !trimmed.split('/').any(|seg| seg == "..") {
        trimmed.to_string()
    } else {
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("architecture.p2a.yaml")
            .to_string()
    }
}

pub(super) fn sanitize_artifact_uri(target: &InputTarget<'_>) -> String {
    match target {
        InputTarget::File(path) => normalize_rel_sarif_path(path),
        InputTarget::Stdin => "stdin://document".to_string(),
        InputTarget::Doc(id) => format!("doc://{id}"),
    }
}

fn append_bundle_results(
    bundle: &ArchitectureReviewBundle,
    artifact_uri: &str,
    rules_by_id: &mut BTreeMap<String, serde_json::Value>,
    results: &mut Vec<serde_json::Value>,
) {
    for f in &bundle.review.findings {
        let sev = f.severity.as_str();
        let status = f.status.as_str();
        let pillar = f.pillar.as_str();
        let level = sarif_level(sev);
        let title_clean = redact_chat_text(&f.title);
        let rationale_clean = redact_chat_text(&f.rationale);

        rules_by_id.entry(f.rule_id.clone()).or_insert_with(|| {
            serde_json::json!({
                "id": f.rule_id,
                "name": title_clean,
                "shortDescription": { "text": title_clean },
                "fullDescription": { "text": rationale_clean },
                "defaultConfiguration": { "level": level },
                "properties": {
                    "pillar": pillar,
                    "severity": sev,
                    "rule_version": f.rule_version,
                }
            })
        });

        let kind = match status {
            "open" => "fail",
            "resolved" => "pass",
            "not_applicable" => "notApplicable",
            _ => "review",
        };
        let logical_locs: Vec<serde_json::Value> = if f.affected_ids.is_empty() {
            vec![serde_json::json!({
                "fullyQualifiedName": bundle.review.document_id,
                "kind": "architecture-document",
            })]
        } else {
            f.affected_ids
                .iter()
                .map(|id| {
                    serde_json::json!({
                        "fullyQualifiedName": id,
                        "kind": "aws-resource",
                    })
                })
                .collect()
        };

        let mut props = serde_json::json!({
            "finding_id": f.finding_id,
            "status": status,
            "pillar": pillar,
            "severity": sev,
            "autofix_available": f.autofix_available,
        });
        if let Some(waiver_id) = &f.active_waiver_id {
            props["active_waiver_id"] = serde_json::json!(waiver_id);
        }

        let mut entry = serde_json::json!({
            "ruleId": f.rule_id,
            "level": level,
            "kind": kind,
            "message": {
                "text": format!("[{}] {}: {}", f.finding_id, title_clean, rationale_clean),
            },
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": { "uri": artifact_uri }
                },
                "logicalLocations": logical_locs,
            }],
            "properties": props
        });

        if status == "waived" {
            let justification = f
                .waiver_note
                .as_deref()
                .map(redact_chat_text)
                .unwrap_or_else(|| "Waived by policy waiver".to_string());
            let mut suppression = serde_json::json!({
                "kind": "external",
                "status": "accepted",
                "justification": justification,
            });
            if let Some(waiver_id) = &f.active_waiver_id {
                suppression["properties"] = serde_json::json!({
                    "waiver_id": waiver_id
                });
            }
            entry["suppressions"] = serde_json::json!([suppression]);
        }

        results.push(entry);
    }
}

fn append_read_error_result(
    artifact_uri: &str,
    error_message: &str,
    rules_by_id: &mut BTreeMap<String, serde_json::Value>,
    results: &mut Vec<serde_json::Value>,
) {
    const READ_ERR_RULE: &str = "P2A-BATCH-READ-ERROR";
    rules_by_id
        .entry(READ_ERR_RULE.to_string())
        .or_insert_with(|| {
            serde_json::json!({
                "id": READ_ERR_RULE,
                "name": "Batch Document Read or Parse Failure",
                "shortDescription": { "text": "Document could not be read or parsed during batch scan" },
                "defaultConfiguration": { "level": "error" },
                "properties": {
                    "pillar": "operational_excellence",
                    "severity": "high",
                }
            })
        });
    results.push(serde_json::json!({
        "ruleId": READ_ERR_RULE,
        "level": "error",
        "kind": "fail",
        "message": { "text": redact_chat_text(error_message) },
        "locations": [{
            "physicalLocation": {
                "artifactLocation": { "uri": artifact_uri }
            }
        }],
        "properties": {
            "status": "open",
            "severity": "high",
            "batch_read_error": true,
        }
    }));
}

fn wrap_sarif_run(
    rules_by_id: BTreeMap<String, serde_json::Value>,
    results: Vec<serde_json::Value>,
    properties: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "prompt2aws",
                    "version": env!("CARGO_PKG_VERSION"),
                    "informationUri": env!("CARGO_PKG_REPOSITORY"),
                    "rules": rules_by_id.into_values().collect::<Vec<_>>(),
                }
            },
            "results": results,
            "properties": properties,
        }]
    })
}

pub(super) fn build_sarif_report(
    bundle: &ArchitectureReviewBundle,
    artifact_uri: &str,
) -> serde_json::Value {
    let mut rules_by_id = BTreeMap::new();
    let mut results = Vec::new();
    append_bundle_results(bundle, artifact_uri, &mut rules_by_id, &mut results);
    wrap_sarif_run(
        rules_by_id,
        results,
        serde_json::json!({
            "document_id": bundle.review.document_id,
            "document_revision": bundle.review.document_revision,
            "ruleset_hash": bundle.review.ruleset_hash,
            "guardrail_passed": bundle.review.guardrail_passed,
            "waived_count": bundle.review.summary.waived_count,
            "expired_waivers_count": bundle.review.summary.expired_waivers_count,
            "effective_monthly_budget_usd": bundle.budget_evaluation.effective_monthly_budget_usd,
            "estimate_status": bundle.budget_evaluation.estimate_status,
            "monthly_budget_estimate_enforced": bundle.budget_evaluation.monthly_budget_estimate_enforced,
            "monthly_budget_enforced": bundle.budget_evaluation.monthly_budget_enforced,
            "budget_evaluation": bundle.budget_evaluation,
        }),
    )
}

pub(super) struct BatchSarifItem<'a> {
    pub artifact_uri: &'a str,
    pub outcome: Result<&'a ArchitectureReviewBundle, &'a str>,
}

pub(super) fn build_batch_sarif_report(items: &[BatchSarifItem<'_>]) -> serde_json::Value {
    let mut rules_by_id = BTreeMap::new();
    let mut results = Vec::new();
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut waived_count = 0usize;
    let mut expired_waivers_count = 0usize;
    let mut all_guardrails_passed = true;
    let mut budget_evaluations = Vec::new();

    for item in items {
        match item.outcome {
            Ok(bundle) => {
                succeeded += 1;
                waived_count += bundle.review.summary.waived_count;
                expired_waivers_count += bundle.review.summary.expired_waivers_count;
                if !bundle.review.guardrail_passed {
                    all_guardrails_passed = false;
                }
                budget_evaluations.push(serde_json::json!({
                    "artifact_uri": item.artifact_uri,
                    "budget_evaluation": bundle.budget_evaluation,
                }));
                append_bundle_results(bundle, item.artifact_uri, &mut rules_by_id, &mut results);
            }
            Err(err_msg) => {
                failed += 1;
                all_guardrails_passed = false;
                append_read_error_result(
                    item.artifact_uri,
                    err_msg,
                    &mut rules_by_id,
                    &mut results,
                );
            }
        }
    }

    wrap_sarif_run(
        rules_by_id,
        results,
        serde_json::json!({
            "mode": "batch_dir",
            "files_scanned": items.len(),
            "files_succeeded": succeeded,
            "files_failed": failed,
            "guardrail_passed": all_guardrails_passed,
            "waived_count": waived_count,
            "expired_waivers_count": expired_waivers_count,
            "monthly_budget_enforced": p2a_application::MONTHLY_BUDGET_ENFORCED,
            "budget_evaluations": budget_evaluations,
        }),
    )
}

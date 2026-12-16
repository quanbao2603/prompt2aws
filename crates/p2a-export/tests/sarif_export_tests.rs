//! Integration tests for pure SARIF 2.1.0 export (`p2a-export::sarif`).

use std::collections::BTreeMap;

use p2a_export::{
    build_batch_sarif_report, build_sarif_report, build_sarif_report_with_budget, doc_artifact_uri,
    SarifBatchItem, SarifBatchReview, SarifBudgetSummary, SarifReviewInput,
    SARIF_BATCH_READ_ERROR_RULE_ID, SARIF_SCHEMA_URI, SARIF_TOOL_NAME, SARIF_VERSION,
};
use p2a_schema::parse_yaml;
use p2a_well_architected::{
    review_architecture, ArchitectureFinding, ArchitectureReviewReport, Confidence,
    FindingSeverity, FindingStatus, ReviewOptions, ReviewSummary, WellArchitectedPillar,
};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

struct SampleFindingSpec<'a> {
    finding_id: &'a str,
    rule_id: &'a str,
    pillar: WellArchitectedPillar,
    severity: FindingSeverity,
    status: FindingStatus,
    affected_ids: Vec<&'a str>,
    title: &'a str,
    rationale: &'a str,
    active_waiver_id: Option<&'a str>,
    waiver_note: Option<&'a str>,
}

fn sample_finding(spec: SampleFindingSpec<'_>) -> ArchitectureFinding {
    ArchitectureFinding {
        finding_id: spec.finding_id.to_string(),
        rule_id: spec.rule_id.to_string(),
        pillar: spec.pillar,
        severity: spec.severity,
        status: spec.status,
        affected_ids: spec.affected_ids.into_iter().map(str::to_string).collect(),
        title: spec.title.to_string(),
        rationale: spec.rationale.to_string(),
        evidence: Vec::new(),
        remediation: Vec::new(),
        confidence: Confidence::High,
        source_fingerprint: "sha256:fp".to_string(),
        rule_version: "1.2".to_string(),
        active_waiver_id: spec.active_waiver_id.map(str::to_string),
        waiver_note: spec.waiver_note.map(str::to_string),
        autofix_available: true,
    }
}

fn sample_report(doc_id: &str, findings: Vec<ArchitectureFinding>) -> ArchitectureReviewReport {
    let open_count = findings
        .iter()
        .filter(|f| f.status == FindingStatus::Open)
        .count();
    let waived_count = findings
        .iter()
        .filter(|f| f.status == FindingStatus::Waived)
        .count();
    let blocking_guardrails = findings
        .iter()
        .filter(|f| {
            f.status == FindingStatus::Open
                && matches!(
                    f.severity,
                    FindingSeverity::Critical | FindingSeverity::High
                )
        })
        .count();

    ArchitectureReviewReport {
        engine_version: "p2a-well-architected/1".to_string(),
        ruleset_version: "aws-wa-guardrails/1.2".to_string(),
        ruleset_hash: "sha256:ruleset123".to_string(),
        document_id: doc_id.to_string(),
        document_revision: 7,
        topology_fingerprint: "sha256:topo123".to_string(),
        strict_guardrails: false,
        guardrail_passed: blocking_guardrails == 0,
        summary: ReviewSummary {
            total_findings: findings.len(),
            open_count,
            unknown_count: 0,
            waived_count,
            expired_waivers_count: 1,
            not_applicable_count: 0,
            blocking_guardrails,
            by_severity: BTreeMap::new(),
            by_pillar: BTreeMap::new(),
        },
        findings,
    }
}

#[test]
fn sarif_schema_rules_logical_locations_redaction_and_suppressions() -> TestResult {
    let report = sample_report(
        "doc-sarif-1",
        vec![
            sample_finding(SampleFindingSpec {
                finding_id: "fnd_med",
                rule_id: "COST-001",
                pillar: WellArchitectedPillar::CostOptimization,
                severity: FindingSeverity::Medium,
                status: FindingStatus::Resolved,
                affected_ids: vec![],
                title: "Resolved finding",
                rationale: "All right",
                active_waiver_id: None,
                waiver_note: None,
            }),
            sample_finding(SampleFindingSpec {
                finding_id: "fnd_crit",
                rule_id: "SEC-002",
                pillar: WellArchitectedPillar::Security,
                severity: FindingSeverity::Critical,
                status: FindingStatus::Open,
                affected_ids: vec!["node_b", "node_a", "node_b"],
                title: "Exposed key AKIAIOSFODNN7EXAMPLE",
                rationale: "Secret leaked in tag",
                active_waiver_id: None,
                waiver_note: None,
            }),
            sample_finding(SampleFindingSpec {
                finding_id: "fnd_waived",
                rule_id: "REL-003",
                pillar: WellArchitectedPillar::Reliability,
                severity: FindingSeverity::High,
                status: FindingStatus::Waived,
                affected_ids: vec!["rds_primary"],
                title: "Single-AZ RDS",
                rationale: "Acceptable in dev",
                active_waiver_id: Some("wvr-42"),
                waiver_note: Some("Approved with token AKIAIOSFODNN7EXAMPLE"),
            }),
            sample_finding(SampleFindingSpec {
                finding_id: "fnd_na",
                rule_id: "OPS-004",
                pillar: WellArchitectedPillar::OperationalExcellence,
                severity: FindingSeverity::Info,
                status: FindingStatus::NotApplicable,
                affected_ids: vec![],
                title: "Not applicable",
                rationale: "No matching nodes",
                active_waiver_id: None,
                waiver_note: None,
            }),
        ],
    );

    let budget = SarifBudgetSummary {
        effective_monthly_budget_usd: Some(250.0),
        estimate_status: "complete".to_string(),
        monthly_budget_estimate_enforced: true,
        monthly_budget_enforced: false,
        budget_evaluation: Some(json!({
            "effective_monthly_budget_usd": 250.0,
            "budget_evaluation": "under_limit",
            "monthly_budget_enforced": false
        })),
    };

    let sarif = build_sarif_report_with_budget(
        &SarifReviewInput::new(&report, &doc_artifact_uri(&report.document_id)).with_budget(budget),
    );
    let json_val: Value = serde_json::from_slice(&sarif.to_pretty_json_bytes()?)?;

    assert_eq!(json_val["$schema"], SARIF_SCHEMA_URI);
    assert_eq!(json_val["version"], SARIF_VERSION);
    let run = &json_val["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], SARIF_TOOL_NAME);

    // Rules are sorted deterministically by rule_id (`COST-001`, `OPS-004`, `REL-003`, `SEC-002`).
    let rule_ids: Vec<&str> = run["tool"]["driver"]["rules"]
        .as_array()
        .ok_or("rules must be array")?
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert_eq!(rule_ids, vec!["COST-001", "OPS-004", "REL-003", "SEC-002"]);

    // Results are sorted by severity (`Critical` -> `High` -> `Medium` -> `Info`).
    let results = run["results"].as_array().ok_or("results must be array")?;
    assert_eq!(results.len(), 4);
    assert_eq!(results[0]["ruleId"], "SEC-002");
    assert_eq!(results[0]["level"], "error");
    assert_eq!(results[0]["kind"], "fail");
    assert_eq!(
        results[0]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "doc://doc-sarif-1"
    );
    let logical_names: Vec<&str> = results[0]["locations"][0]["logicalLocations"]
        .as_array()
        .ok_or("logicalLocations must be array")?
        .iter()
        .filter_map(|l| l["fullyQualifiedName"].as_str())
        .collect();
    assert_eq!(logical_names, vec!["node_a", "node_b"]);

    // Waived finding carries external accepted suppression + redacted justification + waiver_id.
    assert_eq!(results[1]["ruleId"], "REL-003");
    assert_eq!(results[1]["kind"], "review");
    assert_eq!(results[1]["properties"]["active_waiver_id"], "wvr-42");
    assert_eq!(results[1]["suppressions"][0]["kind"], "external");
    assert_eq!(results[1]["suppressions"][0]["status"], "accepted");
    assert_eq!(
        results[1]["suppressions"][0]["properties"]["waiver_id"],
        "wvr-42"
    );
    let rendered_str = sarif.to_pretty_json()?;
    assert!(!rendered_str.contains("AKIAIOSFODNN7EXAMPLE"));

    // Empty `affected_ids` falls back to `architecture-document` logical location.
    assert_eq!(results[2]["kind"], "pass");
    assert_eq!(
        results[2]["locations"][0]["logicalLocations"][0]["kind"],
        "architecture-document"
    );
    assert_eq!(
        results[2]["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
        "doc-sarif-1"
    );
    assert_eq!(results[3]["kind"], "notApplicable");

    // Run properties match CLI & MCP schema.
    assert_eq!(run["properties"]["document_id"], "doc-sarif-1");
    assert_eq!(run["properties"]["document_revision"], 7);
    assert_eq!(run["properties"]["waived_count"], 1);
    assert_eq!(run["properties"]["expired_waivers_count"], 1);
    assert_eq!(run["properties"]["effective_monthly_budget_usd"], 250.0);
    assert_eq!(run["properties"]["monthly_budget_enforced"], false);
    assert_eq!(
        run["properties"]["budget_evaluation"]["budget_evaluation"],
        "under_limit"
    );
    Ok(())
}

#[test]
fn golden_review_and_batch_scan_are_deterministic_regardless_of_input_order() -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let review = review_architecture(
        &doc,
        &ReviewOptions {
            now_epoch_secs: 1_700_000_000,
            monthly_budget_usd: Some(100.0),
            estimated_monthly_usd: Some(250.0),
            include_not_applicable: true,
            ..Default::default()
        },
    )?;

    let single_a =
        build_sarif_report(&review, "fixtures/aws-workload-discovery.p2a.yaml").to_pretty_json()?;
    let single_b =
        build_sarif_report(&review, "fixtures/aws-workload-discovery.p2a.yaml").to_pretty_json()?;
    assert_eq!(single_a, single_b);

    let batch_order_1 = build_batch_sarif_report(
        &[
            SarifBatchItem {
                artifact_uri: "z-broken.p2a.yaml",
                outcome: Err("parse error with secret AKIAIOSFODNN7EXAMPLE"),
            },
            SarifBatchItem {
                artifact_uri: "a-workload.p2a.yaml",
                outcome: Ok(
                    SarifBatchReview::new(&review).with_budget(SarifBudgetSummary {
                        effective_monthly_budget_usd: Some(100.0),
                        estimate_status: "complete".to_string(),
                        monthly_budget_estimate_enforced: true,
                        monthly_budget_enforced: false,
                        budget_evaluation: Some(json!({"budget_evaluation": "exceeded"})),
                    }),
                ),
            },
        ],
        false,
    );
    let batch_order_2 = build_batch_sarif_report(
        &[
            SarifBatchItem {
                artifact_uri: "a-workload.p2a.yaml",
                outcome: Ok(
                    SarifBatchReview::new(&review).with_budget(SarifBudgetSummary {
                        effective_monthly_budget_usd: Some(100.0),
                        estimate_status: "complete".to_string(),
                        monthly_budget_estimate_enforced: true,
                        monthly_budget_enforced: false,
                        budget_evaluation: Some(json!({"budget_evaluation": "exceeded"})),
                    }),
                ),
            },
            SarifBatchItem {
                artifact_uri: "z-broken.p2a.yaml",
                outcome: Err("parse error with secret AKIAIOSFODNN7EXAMPLE"),
            },
        ],
        false,
    );

    let json_1 = batch_order_1.to_pretty_json()?;
    let json_2 = batch_order_2.to_pretty_json()?;
    assert_eq!(json_1, json_2, "batch SARIF must be order-independent");
    assert!(!json_1.contains("AKIAIOSFODNN7EXAMPLE"));

    let val = batch_order_1.to_json_value()?;
    let run = &val["runs"][0];
    assert_eq!(run["properties"]["mode"], "batch_dir");
    assert_eq!(run["properties"]["files_scanned"], 2);
    assert_eq!(run["properties"]["files_succeeded"], 1);
    assert_eq!(run["properties"]["files_failed"], 1);
    assert_eq!(run["properties"]["guardrail_passed"], false);
    assert_eq!(run["properties"]["monthly_budget_enforced"], false);
    assert!(run["results"]
        .as_array()
        .ok_or("results array")?
        .iter()
        .any(|r| r["ruleId"] == SARIF_BATCH_READ_ERROR_RULE_ID
            && r["properties"]["batch_read_error"] == true));
    Ok(())
}

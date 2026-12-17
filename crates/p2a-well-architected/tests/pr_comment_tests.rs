//! Unit & integration tests for 6-pillar PR summary aggregation and `< 4 KiB` Markdown formatting.

use std::collections::BTreeMap;

use p2a_well_architected::{
    aggregate_pr_review_summary, decide_pillar_status, format_pr_comment_markdown,
    render_pr_comment, render_single_review_pr_comment, sanitize_markdown_cell, severity_rank,
    ArchitectureFinding, ArchitectureReviewReport, AwsAuthorityRef, Confidence, EvaluationScope,
    FindingSeverity, FindingSource, FindingStatus, PillarSummaryStatus, PrReviewDocument,
    PrReviewEntry, ReviewSummary, WellArchitectedPillar, MAX_PR_COMMENT_BYTES, PILLARS,
    PR_COMMENT_MARKER,
};

fn sample_finding(
    id: &str,
    rule_id: &str,
    pillar: WellArchitectedPillar,
    severity: FindingSeverity,
    status: FindingStatus,
    title: &str,
) -> ArchitectureFinding {
    ArchitectureFinding {
        finding_id: id.to_string(),
        rule_id: rule_id.to_string(),
        pillar,
        severity,
        status,
        affected_ids: vec!["node_1".to_string()],
        title: title.to_string(),
        rationale: "rationale".to_string(),
        evidence: Vec::new(),
        remediation: Vec::new(),
        confidence: Confidence::High,
        source_fingerprint: "sha256:abc".to_string(),
        rule_version: "1.0".to_string(),
        active_waiver_id: (status == FindingStatus::Waived).then(|| "wvr-1".to_string()),
        waiver_note: (status == FindingStatus::Waived).then(|| "approved".to_string()),
        autofix_available: false,
        source: FindingSource::DesignTimeRule,
        rule_default_severity: Some(severity),
        authority: None,
    }
}

fn build_report(
    doc_id: &str,
    findings: Vec<ArchitectureFinding>,
    expired_waivers_count: usize,
) -> ArchitectureReviewReport {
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
        ruleset_hash: "sha256:ruleset".to_string(),
        document_id: doc_id.to_string(),
        document_revision: 3,
        topology_fingerprint: "sha256:topo".to_string(),
        strict_guardrails: false,
        guardrail_passed: blocking_guardrails == 0,
        summary: ReviewSummary {
            total_findings: findings.len(),
            open_count,
            unknown_count: 0,
            waived_count,
            expired_waivers_count,
            not_applicable_count: 0,
            blocking_guardrails,
            by_severity: BTreeMap::new(),
            by_pillar: BTreeMap::new(),
        },
        findings,
    }
}

#[test]
fn single_file_all_pass_renders_marker_and_six_pillars() {
    let report = build_report(
        "doc-clean",
        vec![sample_finding(
            "fnd_1",
            "SEC-01",
            WellArchitectedPillar::Security,
            FindingSeverity::High,
            FindingStatus::Waived,
            "Waived finding",
        )],
        0,
    );

    let md = render_single_review_pr_comment(
        &report,
        "arch/prod.p2a.yaml",
        Some(42.5),
        Some(100.0),
        true,
    );

    assert!(md.starts_with(PR_COMMENT_MARKER));
    assert!(md.len() < MAX_PR_COMMENT_BYTES);
    assert!(md.contains("**Status:** **PASS**"));
    assert!(md.contains("$42.50/mo"));
    assert!(md.contains("(budget: `$100.00/mo`)"));
    assert!(md.contains("No open findings."));
    for pillar in PILLARS {
        assert!(md.contains(pillar.display_name()));
    }
    assert!(md.contains("| Security | 0 | 0 | 1 | PASS |"));
}

#[test]
fn multi_file_rollup_computes_blocked_warn_pass_and_read_errors() {
    let rep_a = build_report(
        "doc-a",
        vec![
            sample_finding(
                "fnd_sec_crit",
                "SEC-CRIT",
                WellArchitectedPillar::Security,
                FindingSeverity::Critical,
                FindingStatus::Open,
                "Critical public DB",
            ),
            sample_finding(
                "fnd_cost_med",
                "COST-MED",
                WellArchitectedPillar::CostOptimization,
                FindingSeverity::Medium,
                FindingStatus::Open,
                "Medium idle NAT",
            ),
        ],
        1,
    );
    let rep_b = build_report(
        "doc-b",
        vec![
            sample_finding(
                "fnd_rel_high",
                "REL-HIGH",
                WellArchitectedPillar::Reliability,
                FindingSeverity::High,
                FindingStatus::Open,
                "Single-AZ RDS",
            ),
            sample_finding(
                "fnd_ops_waived",
                "OPS-WVR",
                WellArchitectedPillar::OperationalExcellence,
                FindingSeverity::Medium,
                FindingStatus::Waived,
                "Waived retention",
            ),
            sample_finding(
                "fnd_perf_low",
                "PERF-LOW",
                WellArchitectedPillar::PerformanceEfficiency,
                FindingSeverity::Low,
                FindingStatus::Open,
                "Non-graviton instance",
            ),
        ],
        2,
    );

    let entries = vec![
        PrReviewEntry::ok(
            "a.p2a.yaml",
            PrReviewDocument::new(&rep_a).with_estimated_monthly_usd(120.25),
        ),
        PrReviewEntry::ok(
            "b.p2a.yaml",
            PrReviewDocument::new(&rep_b).with_estimated_monthly_usd(80.75),
        ),
        PrReviewEntry::err("broken.p2a.yaml", "invalid YAML AKIAIOSFODNN7EXAMPLE"),
    ];

    let summary = aggregate_pr_review_summary(&entries, "arch/", Some(150.0), false);
    assert_eq!(summary.files_scanned, 3);
    assert_eq!(summary.read_errors, 1);
    assert!(!summary.passed);
    assert!((summary.total_estimated_monthly_usd - 201.0).abs() < 1e-6);
    assert_eq!(summary.budget_usd, Some(150.0));
    assert_eq!(summary.open_count, 4);
    assert_eq!(summary.waived_count, 1);
    assert_eq!(summary.expired_waivers_count, 3);
    assert_eq!(summary.pillars.len(), 6);

    let by_pillar: BTreeMap<_, _> = summary
        .pillars
        .iter()
        .map(|p| (p.pillar, p.clone()))
        .collect();
    assert_eq!(
        by_pillar[&WellArchitectedPillar::OperationalExcellence].status,
        PillarSummaryStatus::Pass
    );
    assert_eq!(
        by_pillar[&WellArchitectedPillar::OperationalExcellence].waived_count,
        1
    );
    assert_eq!(
        by_pillar[&WellArchitectedPillar::Security].status,
        PillarSummaryStatus::Blocked
    );
    assert_eq!(
        by_pillar[&WellArchitectedPillar::Reliability].status,
        PillarSummaryStatus::Blocked
    );
    assert_eq!(
        by_pillar[&WellArchitectedPillar::PerformanceEfficiency].status,
        PillarSummaryStatus::Warn
    );
    assert_eq!(
        by_pillar[&WellArchitectedPillar::CostOptimization].status,
        PillarSummaryStatus::Warn
    );
    assert_eq!(
        by_pillar[&WellArchitectedPillar::Sustainability].status,
        PillarSummaryStatus::Pass
    );

    // Ordering: critical & read errors first (rank 0), then high (1), medium (2), low (3).
    assert_eq!(summary.blocking_findings.len(), 5);
    assert_eq!(summary.blocking_findings[0].rule_id, "SEC-CRIT");
    assert!(summary.blocking_findings[1].is_read_error);
    assert_eq!(summary.blocking_findings[2].rule_id, "REL-HIGH");
    assert_eq!(summary.blocking_findings[3].rule_id, "COST-MED");
    assert_eq!(summary.blocking_findings[4].rule_id, "PERF-LOW");

    let md = format_pr_comment_markdown(&summary);
    assert!(md.starts_with(PR_COMMENT_MARKER));
    assert!(md.len() < MAX_PR_COMMENT_BYTES);
    assert!(md.contains("**Status:** **BLOCKED**"));
    assert!(md.contains("`$201.00/mo` (budget: `$150.00/mo`)"));
    assert!(md.contains("| Security | 1 | 1 | 0 | BLOCKED |"));
    assert!(md.contains("| Cost Optimization | 1 | 0 | 0 | WARN |"));
    assert!(md.contains("| Sustainability | 0 | 0 | 0 | PASS |"));
    assert!(md.contains("`READ-ERROR`"));
    assert!(!md.contains("AKIAIOSFODNN7EXAMPLE"));
}

#[test]
fn large_number_of_findings_respects_strict_4096_byte_bound_and_omission_note() {
    let mut findings = Vec::new();
    for i in 0..40 {
        findings.push(sample_finding(
            &format!("fnd_{i:02}"),
            &format!("RULE-{i:02}"),
            WellArchitectedPillar::Security,
            if i < 2 {
                FindingSeverity::Critical
            } else {
                FindingSeverity::Medium
            },
            FindingStatus::Open,
            &format!("Tiếng Việt finding #{i:02} with long explanation text to fill rows"),
        ));
    }
    let report = build_report("doc-many", findings, 0);
    let md = render_pr_comment(
        &[PrReviewEntry::ok(
            "very/long/nested/architecture/path/to/workload.p2a.yaml",
            PrReviewDocument::new(&report).with_estimated_monthly_usd(999.99),
        )],
        "very/long/nested/architecture/path/to/workload.p2a.yaml",
        None,
        false,
    );

    assert!(md.contains(PR_COMMENT_MARKER));
    assert!(
        md.len() < MAX_PR_COMMENT_BYTES,
        "PR comment exceeded < 4096 byte ceiling: {}",
        md.len()
    );
    assert!(md.contains("_Omitted 32 additional finding(s)._"));
    assert!(std::str::from_utf8(md.as_bytes()).is_ok());
}

#[test]
fn multibyte_utf8_overflow_truncates_cleanly_below_4096_bytes() {
    let mut findings = Vec::new();
    let mb_title = "🚀".repeat(60);
    let mb_rule = "規".repeat(30);
    let mb_uri = "ă".repeat(45);
    for i in 0..8 {
        findings.push(sample_finding(
            &format!("fnd_{i}"),
            &format!("{mb_rule}{i}"),
            WellArchitectedPillar::Security,
            FindingSeverity::Critical,
            FindingStatus::Open,
            &mb_title,
        ));
    }
    let report = build_report("doc-utf8", findings, 0);
    let md = render_pr_comment(
        &[PrReviewEntry::ok(
            &mb_uri,
            PrReviewDocument::new(&report).with_estimated_monthly_usd(12.34),
        )],
        &"ă".repeat(80),
        Some(50.0),
        false,
    );

    assert!(md.starts_with(PR_COMMENT_MARKER));
    assert!(
        md.len() < MAX_PR_COMMENT_BYTES,
        "UTF-8 overflow exceeded < 4096 byte bound: {}",
        md.len()
    );
    assert!(std::str::from_utf8(md.as_bytes()).is_ok());
}

#[test]
fn pillar_status_severity_rank_sanitize_and_authority_badge_contracts() {
    assert_eq!(PILLARS.len(), 6);
    assert_eq!(decide_pillar_status(0, 0), PillarSummaryStatus::Pass);
    assert_eq!(decide_pillar_status(2, 0), PillarSummaryStatus::Warn);
    assert_eq!(decide_pillar_status(2, 1), PillarSummaryStatus::Blocked);
    assert_eq!(decide_pillar_status(0, 1), PillarSummaryStatus::Blocked);

    assert_eq!(severity_rank(FindingSeverity::Critical), 0);
    assert_eq!(severity_rank(FindingSeverity::High), 1);
    assert_eq!(severity_rank(FindingSeverity::Medium), 2);
    assert_eq!(severity_rank(FindingSeverity::Low), 3);
    assert_eq!(severity_rank(FindingSeverity::Info), 4);
    assert_eq!(severity_rank(FindingSeverity::Unknown), 4);

    let cell = sanitize_markdown_cell("line1\nAKIAIOSFODNN7EXAMPLE|pipe", 80);
    assert!(!cell.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!cell.contains('\n'));
    assert!(cell.contains("\\|pipe"));
    assert_eq!(sanitize_markdown_cell("abcdefghij", 7), "abcd...");
    assert_eq!(sanitize_markdown_cell("abcdef", 2), "ab");

    let mut finding = sample_finding(
        "fnd_s3",
        "SEC-S3-PUBLIC-001",
        WellArchitectedPillar::Security,
        FindingSeverity::High,
        FindingStatus::Open,
        "S3 disables Block Public Access",
    );
    finding.authority = Some(AwsAuthorityRef {
        wa_best_practice_id: "SEC08-BP04".to_string(),
        security_hub_control_id: Some("S3.8".to_string()),
        aws_config_rule_id: Some("s3-bucket-level-public-access-prohibited".to_string()),
        aws_doc_url: "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html".to_string(),
        evaluation_scope: EvaluationScope::ConfigMetadataRequired,
    });
    let report = build_report("doc-auth", vec![finding], 0);
    let md = render_single_review_pr_comment(&report, "arch.p2a.yaml", Some(10.0), None, false);
    assert!(md.contains("SEC08-BP04 / S3.8"));
    assert!(md.contains("https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html"));
    assert!(md.len() < MAX_PR_COMMENT_BYTES);
}

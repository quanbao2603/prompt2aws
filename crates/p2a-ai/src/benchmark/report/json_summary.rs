use std::collections::BTreeMap;

use p2a_schema::{
    ArchitectureDocument, DocumentMeta, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

use crate::benchmark::{
    BenchmarkTier, VisionBenchmarkCaseInput, VisionBenchmarkCaseRun, VisionBenchmarkManifest,
    VisionBenchmarkReport, VisionBenchmarkScorer, VisionBenchmarkSuiteReport,
    VisionBenchmarkTierSummary, VisionGroundTruth,
};

/// Aggregates per-case outputs against `manifest` and `ground_truths` into separate Tier A/B/C summaries.
pub fn aggregate_suite_report(
    manifest: &VisionBenchmarkManifest,
    ground_truths: &BTreeMap<String, VisionGroundTruth>,
    inputs: &[VisionBenchmarkCaseInput],
    phase: &str,
    provider: Option<&str>,
    model: Option<&str>,
    endpoint: Option<&str>,
) -> VisionBenchmarkSuiteReport {
    let input_by_id: BTreeMap<&str, &VisionBenchmarkCaseInput> =
        inputs.iter().map(|i| (i.case_id.as_str(), i)).collect();
    let empty_doc = empty_architecture_document();

    let mut cases = Vec::new();
    for entry in &manifest.cases {
        let Some(&input) = input_by_id.get(entry.case_id.as_str()) else {
            continue;
        };
        let report = ground_truths.get(&entry.case_id).map(|gt| {
            let doc = input.predicted.as_ref().unwrap_or(&empty_doc);
            VisionBenchmarkScorer::score_with_telemetry(
                doc,
                input.pass1_predicted.as_ref(),
                gt,
                input.elapsed_ms,
                input.total_tokens,
            )
        });
        let status = if input.status.trim().is_empty() {
            if input.error.is_some() {
                "error".to_string()
            } else if input.predicted.is_some() {
                "ready_for_approval".to_string()
            } else {
                "validation_failed".to_string()
            }
        } else {
            input.status.clone()
        };
        cases.push(VisionBenchmarkCaseRun {
            case_id: entry.case_id.clone(),
            image_file: entry.image_file.clone(),
            tier: entry.tier,
            is_preflight: entry.is_preflight,
            title: entry.title.clone(),
            status,
            report,
            elapsed_ms: input.elapsed_ms,
            total_tokens: input.total_tokens,
            rounds_used: input.rounds_used,
            validation_errors: input.validation_errors,
            validation_warnings: input.validation_warnings,
            error: input.error.clone(),
        });
    }

    let tiers = [
        BenchmarkTier::TierA,
        BenchmarkTier::TierB,
        BenchmarkTier::TierC,
    ]
    .into_iter()
    .map(|tier| summarize_tier(tier, &cases))
    .collect();

    VisionBenchmarkSuiteReport {
        suite_id: manifest.suite_id.clone(),
        phase: phase.to_string(),
        provider: provider.map(str::to_string),
        model: model.map(str::to_string),
        endpoint: endpoint.map(str::to_string),
        tiers,
        cases,
    }
}

fn empty_architecture_document() -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "empty".to_string(),
            title: "Empty".to_string(),
            description: None,
            default_region: None,
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: Vec::new(),
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

fn summarize_tier(
    tier: BenchmarkTier,
    cases: &[VisionBenchmarkCaseRun],
) -> VisionBenchmarkTierSummary {
    let tier_cases: Vec<&VisionBenchmarkCaseRun> =
        cases.iter().filter(|c| c.tier == tier).collect();
    let total_cases = tier_cases.len();
    let scored_reports: Vec<&VisionBenchmarkReport> = tier_cases
        .iter()
        .filter_map(|c| c.report.as_ref())
        .collect();
    let scored_cases = scored_reports.len();

    let passed_cases = tier_cases.iter().filter(|c| is_case_passed(c)).count();
    let failed_cases = total_cases.saturating_sub(passed_cases);

    let mean_of = |f: fn(&VisionBenchmarkReport) -> f64| -> f64 {
        if scored_cases == 0 {
            0.0
        } else {
            scored_reports.iter().map(|r| f(r)).sum::<f64>() / scored_cases as f64
        }
    };

    let retried_cases = tier_cases
        .iter()
        .filter(|c| {
            let had_pass2 = c
                .report
                .as_ref()
                .is_some_and(|r| r.pass1_overall_f1.is_some());
            let base_rounds = if had_pass2 { 2 } else { 1 };
            c.validation_errors > 0
                || c.status.eq_ignore_ascii_case("validation_failed")
                || c.rounds_used.unwrap_or(1) > base_rounds
        })
        .count();
    let validation_retry_rate = if total_cases == 0 {
        0.0
    } else {
        retried_cases as f64 / total_cases as f64
    };

    let pass_cases: Vec<(f64, f64, f64)> = scored_reports
        .iter()
        .filter_map(|r| {
            r.pass1_overall_f1
                .zip(r.pass2_overall_f1)
                .zip(r.pass_delta_f1)
                .map(|((p1, p2), d)| (p1, p2, d))
        })
        .collect();
    let (mean_pass1_f1, mean_pass2_f1, mean_pass_delta_f1) = if pass_cases.is_empty() {
        (None, None, None)
    } else {
        let n = pass_cases.len() as f64;
        (
            Some(pass_cases.iter().map(|x| x.0).sum::<f64>() / n),
            Some(pass_cases.iter().map(|x| x.1).sum::<f64>() / n),
            Some(pass_cases.iter().map(|x| x.2).sum::<f64>() / n),
        )
    };

    VisionBenchmarkTierSummary {
        tier,
        total_cases,
        scored_cases,
        passed_cases,
        failed_cases,
        mean_container_f1: mean_of(|r| r.containers.f1),
        mean_node_f1: mean_of(|r| r.nodes.f1),
        mean_edge_f1: mean_of(|r| r.edges.f1),
        mean_overall_f1: mean_of(|r| r.overall_f1),
        total_isolated_nodes: scored_reports.iter().map(|r| r.isolated_node_count).sum(),
        total_direction_warnings: scored_reports
            .iter()
            .map(|r| r.direction_warnings.len())
            .sum(),
        total_extra_edges: scored_reports.iter().map(|r| r.extra_edges_count).sum(),
        validation_retry_rate,
        mean_pass1_f1,
        mean_pass2_f1,
        mean_pass_delta_f1,
        total_elapsed_ms: tier_cases.iter().filter_map(|c| c.elapsed_ms).sum(),
        total_tokens: tier_cases
            .iter()
            .filter_map(|c| c.total_tokens.map(u64::from))
            .sum(),
    }
}

fn is_case_passed(run: &VisionBenchmarkCaseRun) -> bool {
    let st = run.status.trim().to_ascii_lowercase();
    matches!(st.as_str(), "ready_for_approval" | "passed" | "ok")
        || (st.is_empty()
            && run.error.is_none()
            && run.validation_errors == 0
            && (run.report.is_some() || run.tier == BenchmarkTier::TierC))
}

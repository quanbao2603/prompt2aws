//! Pure suite aggregation and Markdown report rendering (`crates/p2a-ai/src/benchmark/report.rs`).
//!
//! Zero OS, filesystem, network, or async runtime dependencies (`wasm32` clean).

use std::collections::BTreeMap;
use std::fmt::Write;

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

/// Renders deterministic Markdown tables for Tier A/B/C summaries, per-image F1, and optional baseline deltas.
pub fn render_markdown_report(
    current: &VisionBenchmarkSuiteReport,
    baseline: Option<&VisionBenchmarkSuiteReport>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# Vision Benchmark Report (`{}`)\n", current.phase);
    let _ = writeln!(out, "- **Suite:** `{}`", current.suite_id);
    if let Some(p) = current.provider.as_deref() {
        let _ = writeln!(out, "- **Provider:** `{p}`");
    }
    if let Some(m) = current.model.as_deref() {
        let _ = writeln!(out, "- **Model:** `{m}`");
    }
    if let Some(e) = current.endpoint.as_deref() {
        let _ = writeln!(out, "- **Endpoint:** `{e}`");
    }
    let _ = writeln!(out);

    render_tier_summary_table(&mut out, current);
    if let Some(base) = baseline {
        render_baseline_delta_table(&mut out, current, base);
    }
    render_per_case_table(&mut out, current, baseline);
    render_diagnostics_section(&mut out, current);
    out
}

fn render_tier_summary_table(out: &mut String, suite: &VisionBenchmarkSuiteReport) {
    let _ = writeln!(out, "## Tier Summary\n");
    let _ = writeln!(
        out,
        "| Tier | Cases | Scored | Passed | Container F1 | Node F1 | Edge F1 | Overall F1 | Isolated | Dir Warns | Extra Edges | Retry Rate | Pass1->Pass2 | Elapsed (ms) | Tokens |"
    );
    let _ = writeln!(
        out,
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
    );
    for t in &suite.tiers {
        let delta_str = t
            .mean_pass_delta_f1
            .map_or_else(|| "n/a".to_string(), fmt_signed);
        let _ = writeln!(
            out,
            "| Tier {} | {} | {} | {} | {:.3} | {:.3} | {:.3} | {:.3} | {} | {} | {} | {:.1}% | {} | {} | {} |",
            t.tier,
            t.total_cases,
            t.scored_cases,
            t.passed_cases,
            t.mean_container_f1,
            t.mean_node_f1,
            t.mean_edge_f1,
            t.mean_overall_f1,
            t.total_isolated_nodes,
            t.total_direction_warnings,
            t.total_extra_edges,
            t.validation_retry_rate * 100.0,
            delta_str,
            t.total_elapsed_ms,
            t.total_tokens,
        );
    }
    let _ = writeln!(out);
}

fn render_baseline_delta_table(
    out: &mut String,
    current: &VisionBenchmarkSuiteReport,
    baseline: &VisionBenchmarkSuiteReport,
) {
    let base_by_tier: BTreeMap<BenchmarkTier, &VisionBenchmarkTierSummary> =
        baseline.tiers.iter().map(|t| (t.tier, t)).collect();
    let _ = writeln!(out, "## Before vs After (Tier Deltas)\n");
    let _ = writeln!(
        out,
        "| Tier | Base Overall | Curr Overall | Overall Delta | Base Node | Curr Node | Node Delta | Base Edge | Curr Edge | Edge Delta | Extra Edges Delta | Isolated Delta |"
    );
    let _ = writeln!(
        out,
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
    );
    for curr in &current.tiers {
        let Some(base) = base_by_tier.get(&curr.tier) else {
            continue;
        };
        let extra_delta = curr.total_extra_edges as isize - base.total_extra_edges as isize;
        let iso_delta = curr.total_isolated_nodes as isize - base.total_isolated_nodes as isize;
        let _ = writeln!(
            out,
            "| Tier {} | {:.3} | {:.3} | {} | {:.3} | {:.3} | {} | {:.3} | {:.3} | {} | {:+} | {:+} |",
            curr.tier,
            base.mean_overall_f1,
            curr.mean_overall_f1,
            fmt_signed(curr.mean_overall_f1 - base.mean_overall_f1),
            base.mean_node_f1,
            curr.mean_node_f1,
            fmt_signed(curr.mean_node_f1 - base.mean_node_f1),
            base.mean_edge_f1,
            curr.mean_edge_f1,
            fmt_signed(curr.mean_edge_f1 - base.mean_edge_f1),
            extra_delta,
            iso_delta,
        );
    }
    let _ = writeln!(out);
}

fn render_per_case_table(
    out: &mut String,
    current: &VisionBenchmarkSuiteReport,
    baseline: Option<&VisionBenchmarkSuiteReport>,
) {
    let base_cases: BTreeMap<&str, &VisionBenchmarkCaseRun> = baseline
        .map(|b| b.cases.iter().map(|c| (c.case_id.as_str(), c)).collect())
        .unwrap_or_default();

    let _ = writeln!(out, "## Per-Image F1 Breakdown\n");
    if baseline.is_some() {
        let _ = writeln!(
            out,
            "| Tier | Case ID | Image | Status | Container F1 | Node F1 | Edge F1 | Overall F1 | Base F1 | Delta | Pass1->Pass2 | Isolated | Extra Edges | Dir Warns | Tokens | Elapsed (ms) |"
        );
        let _ = writeln!(
            out,
            "|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
        );
    } else {
        let _ = writeln!(
            out,
            "| Tier | Case ID | Image | Status | Container F1 | Node F1 | Edge F1 | Overall F1 | Pass1->Pass2 | Isolated | Extra Edges | Dir Warns | Tokens | Elapsed (ms) |"
        );
        let _ = writeln!(
            out,
            "|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
        );
    }

    for c in &current.cases {
        let (cf1, nf1, ef1, of1, p_delta, iso, extra_e, dwarns) = match c.report.as_ref() {
            Some(r) => (
                format!("{:.3}", r.containers.f1),
                format!("{:.3}", r.nodes.f1),
                format!("{:.3}", r.edges.f1),
                format!("{:.3}", r.overall_f1),
                r.pass_delta_f1
                    .map_or_else(|| "n/a".to_string(), fmt_signed),
                r.isolated_node_count.to_string(),
                r.extra_edges_count.to_string(),
                r.direction_warnings.len().to_string(),
            ),
            None => (
                "n/a".into(),
                "n/a".into(),
                "n/a".into(),
                "n/a".into(),
                "n/a".into(),
                "n/a".into(),
                "n/a".into(),
                "n/a".into(),
            ),
        };
        let toks = c
            .total_tokens
            .map_or_else(|| "n/a".to_string(), |t| t.to_string());
        let ms = c
            .elapsed_ms
            .map_or_else(|| "n/a".to_string(), |m| m.to_string());

        if baseline.is_some() {
            let base_f1 = base_cases
                .get(c.case_id.as_str())
                .and_then(|b| b.report.as_ref())
                .map(|r| r.overall_f1);
            let curr_f1 = c.report.as_ref().map(|r| r.overall_f1);
            let (bf1_str, delta_str) = match (base_f1, curr_f1) {
                (Some(b), Some(cur)) => (format!("{b:.3}"), fmt_signed(cur - b)),
                (Some(b), None) => (format!("{b:.3}"), "n/a".to_string()),
                _ => ("n/a".to_string(), "n/a".to_string()),
            };
            let _ = writeln!(
                out,
                "| {} | `{}` | `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                c.tier,
                c.case_id,
                c.image_file,
                c.status,
                cf1,
                nf1,
                ef1,
                of1,
                bf1_str,
                delta_str,
                p_delta,
                iso,
                extra_e,
                dwarns,
                toks,
                ms,
            );
        } else {
            let _ = writeln!(
                out,
                "| {} | `{}` | `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                c.tier,
                c.case_id,
                c.image_file,
                c.status,
                cf1,
                nf1,
                ef1,
                of1,
                p_delta,
                iso,
                extra_e,
                dwarns,
                toks,
                ms,
            );
        }
    }
    let _ = writeln!(out);
}

fn render_diagnostics_section(out: &mut String, current: &VisionBenchmarkSuiteReport) {
    let mut has_notes = false;
    for c in &current.cases {
        let missing = c
            .report
            .as_ref()
            .map(|r| r.missing_nodes.as_slice())
            .unwrap_or(&[]);
        let extra = c
            .report
            .as_ref()
            .map(|r| r.extra_nodes.as_slice())
            .unwrap_or(&[]);
        let warns = c
            .report
            .as_ref()
            .map(|r| r.direction_warnings.as_slice())
            .unwrap_or(&[]);
        if missing.is_empty() && extra.is_empty() && warns.is_empty() && c.error.is_none() {
            continue;
        }
        if !has_notes {
            let _ = writeln!(out, "## Case Diagnostics\n");
            has_notes = true;
        }
        let _ = writeln!(out, "- **`{}` (`{}`):**", c.case_id, c.image_file);
        if let Some(err) = c.error.as_deref() {
            let _ = writeln!(out, "  - Error: `{err}`");
        }
        if !missing.is_empty() {
            let _ = writeln!(out, "  - Missing nodes: {}", missing.join(", "));
        }
        if !extra.is_empty() {
            let _ = writeln!(out, "  - Extra nodes: {}", extra.join(", "));
        }
        for w in warns {
            let _ = writeln!(out, "  - Direction warning: {w}");
        }
    }
}

fn fmt_signed(val: f64) -> String {
    if val >= 0.0 {
        format!("+{val:.3}")
    } else {
        format!("{val:.3}")
    }
}

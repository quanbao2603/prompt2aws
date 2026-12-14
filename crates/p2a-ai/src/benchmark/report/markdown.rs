use std::collections::BTreeMap;
use std::fmt::Write;

use crate::benchmark::{
    BenchmarkTier, VisionBenchmarkCaseRun, VisionBenchmarkSuiteReport, VisionBenchmarkTierSummary,
};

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

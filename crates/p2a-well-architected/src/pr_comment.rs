//! Canonical 6-pillar AWS Well-Architected PR summary aggregator and bounded `< 4 KiB` Markdown formatter.

use std::collections::BTreeMap;

use p2a_security_core::Redactor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{
    ArchitectureReviewReport, FindingSeverity, FindingStatus, WellArchitectedPillar,
};

/// Stable HTML comment marker identifying `prompt2aws` PR review summaries.
pub const PR_COMMENT_MARKER: &str = "<!-- prompt2aws-review-summary -->";

/// Strict upper bound (4 KiB exclusive: `< 4096` bytes) for generated PR comment Markdown.
pub const MAX_PR_COMMENT_BYTES: usize = 4096;

/// Canonical 6 AWS Well-Architected pillars in deterministic summary table order.
pub const PILLARS: [WellArchitectedPillar; 6] = WellArchitectedPillar::ALL;

const MAX_BLOCKING_ROWS: usize = 8;

/// Rollup status for a single AWS Well-Architected pillar in a PR summary.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PillarSummaryStatus {
    Pass,
    Warn,
    Blocked,
}

impl PillarSummaryStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Blocked => "BLOCKED",
        }
    }
}

/// Decides pillar status from open and critical/high open counts (`BLOCKED` > `WARN` > `PASS`).
pub const fn decide_pillar_status(
    open_count: usize,
    critical_high_open_count: usize,
) -> PillarSummaryStatus {
    if critical_high_open_count > 0 {
        PillarSummaryStatus::Blocked
    } else if open_count > 0 {
        PillarSummaryStatus::Warn
    } else {
        PillarSummaryStatus::Pass
    }
}

/// Deterministic severity priority rank (`0` = highest urgency).
pub const fn severity_rank(severity: FindingSeverity) -> u8 {
    match severity {
        FindingSeverity::Critical => 0,
        FindingSeverity::High => 1,
        FindingSeverity::Medium => 2,
        FindingSeverity::Low => 3,
        FindingSeverity::Info | FindingSeverity::Unknown => 4,
    }
}

/// Redacts secrets, collapses newlines, escapes Markdown table pipes, and bounds cell width.
pub fn sanitize_markdown_cell(raw: &str, max_chars: usize) -> String {
    let (redacted, _) = Redactor::new().redact_text(raw);
    let cleaned = redacted.replace(['\r', '\n'], " ").replace('|', "\\|");
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else if max_chars <= 3 {
        trimmed.chars().take(max_chars).collect()
    } else {
        let mut s: String = trimmed.chars().take(max_chars - 3).collect();
        s.push_str("...");
        s
    }
}

/// Aggregated counters and status for a single Well-Architected pillar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PillarSummary {
    pub pillar: WellArchitectedPillar,
    pub open_count: usize,
    pub critical_high_open_count: usize,
    pub waived_count: usize,
    pub status: PillarSummaryStatus,
}

/// Single open finding or batch read error eligible for the top blocking findings table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PrBlockingFinding {
    pub artifact_uri: String,
    pub rule_id: String,
    pub severity: FindingSeverity,
    pub title: String,
    pub is_read_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_doc_url: Option<String>,
}

impl PrBlockingFinding {
    /// Returns ordering rank (`0` for read errors and critical findings).
    pub const fn sort_rank(&self) -> u8 {
        if self.is_read_error {
            0
        } else {
            severity_rank(self.severity)
        }
    }
}

/// Review report paired with an optional estimated monthly cost (USD) for PR rollup.
#[derive(Debug, Clone, Copy)]
pub struct PrReviewDocument<'a> {
    pub report: &'a ArchitectureReviewReport,
    pub estimated_monthly_usd: Option<f64>,
}

impl<'a> PrReviewDocument<'a> {
    pub const fn new(report: &'a ArchitectureReviewReport) -> Self {
        Self {
            report,
            estimated_monthly_usd: None,
        }
    }

    pub const fn with_estimated_monthly_usd(mut self, usd: f64) -> Self {
        self.estimated_monthly_usd = Some(usd);
        self
    }
}

/// Single evaluated artifact entry (review report or read/parse error) for PR summary rollup.
#[derive(Debug, Clone, Copy)]
pub struct PrReviewEntry<'a> {
    pub artifact_uri: &'a str,
    pub outcome: Result<PrReviewDocument<'a>, &'a str>,
}

impl<'a> PrReviewEntry<'a> {
    pub const fn ok(artifact_uri: &'a str, document: PrReviewDocument<'a>) -> Self {
        Self {
            artifact_uri,
            outcome: Ok(document),
        }
    }

    pub const fn err(artifact_uri: &'a str, message: &'a str) -> Self {
        Self {
            artifact_uri,
            outcome: Err(message),
        }
    }
}

/// Pure aggregated 6-pillar PR review summary ready for Markdown or structured JSON rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PrReviewSummary {
    pub target_label: String,
    pub files_scanned: usize,
    pub read_errors: usize,
    pub passed: bool,
    pub total_estimated_monthly_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
    pub open_count: usize,
    pub waived_count: usize,
    pub expired_waivers_count: usize,
    pub pillars: Vec<PillarSummary>,
    pub blocking_findings: Vec<PrBlockingFinding>,
}

#[derive(Default)]
struct PillarCounts {
    open: usize,
    critical_high_open: usize,
    waived: usize,
}

/// Aggregates single or multi-file Well-Architected reports into a canonical 6-pillar [`PrReviewSummary`].
pub fn aggregate_pr_review_summary(
    entries: &[PrReviewEntry<'_>],
    target_label: &str,
    budget_usd: Option<f64>,
    passed: bool,
) -> PrReviewSummary {
    let mut total_estimated_monthly_usd = 0.0_f64;
    let mut open_count = 0usize;
    let mut waived_count = 0usize;
    let mut expired_waivers_count = 0usize;
    let mut read_errors = 0usize;
    let mut blocking_findings = Vec::new();
    let mut counts: BTreeMap<WellArchitectedPillar, PillarCounts> = BTreeMap::new();

    for entry in entries {
        match entry.outcome {
            Ok(doc) => {
                if let Some(est) = doc
                    .estimated_monthly_usd
                    .filter(|v| v.is_finite() && *v >= 0.0)
                {
                    total_estimated_monthly_usd += est;
                }
                open_count += doc.report.summary.open_count;
                waived_count += doc.report.summary.waived_count;
                expired_waivers_count += doc.report.summary.expired_waivers_count;

                for f in &doc.report.findings {
                    let pillar_counts = counts.entry(f.pillar).or_default();
                    match f.status {
                        FindingStatus::Open => {
                            pillar_counts.open += 1;
                            if matches!(
                                f.severity,
                                FindingSeverity::Critical | FindingSeverity::High
                            ) {
                                pillar_counts.critical_high_open += 1;
                            }
                            let authority_badge =
                                f.authority
                                    .as_ref()
                                    .map(|a| match &a.security_hub_control_id {
                                        Some(sh) => format!("{} / {}", a.wa_best_practice_id, sh),
                                        None => a.wa_best_practice_id.clone(),
                                    });
                            let aws_doc_url = f.authority.as_ref().and_then(|a| {
                                a.aws_doc_url
                                    .starts_with("https://docs.aws.amazon.com/")
                                    .then(|| a.aws_doc_url.clone())
                            });
                            blocking_findings.push(PrBlockingFinding {
                                artifact_uri: entry.artifact_uri.to_string(),
                                rule_id: f.rule_id.clone(),
                                severity: f.severity,
                                title: f.title.clone(),
                                is_read_error: false,
                                authority_badge,
                                aws_doc_url,
                            });
                        }
                        FindingStatus::Waived => {
                            pillar_counts.waived += 1;
                        }
                        _ => {}
                    }
                }
            }
            Err(err_msg) => {
                read_errors += 1;
                blocking_findings.push(PrBlockingFinding {
                    artifact_uri: entry.artifact_uri.to_string(),
                    rule_id: "READ-ERROR".to_string(),
                    severity: FindingSeverity::High,
                    title: err_msg.to_string(),
                    is_read_error: true,
                    authority_badge: None,
                    aws_doc_url: None,
                });
            }
        }
    }

    blocking_findings.sort_by_key(PrBlockingFinding::sort_rank);

    let pillars = PILLARS
        .iter()
        .map(|&pillar| {
            let c = counts.get(&pillar);
            let open = c.map_or(0, |v| v.open);
            let critical_high_open = c.map_or(0, |v| v.critical_high_open);
            let waived = c.map_or(0, |v| v.waived);
            PillarSummary {
                pillar,
                open_count: open,
                critical_high_open_count: critical_high_open,
                waived_count: waived,
                status: decide_pillar_status(open, critical_high_open),
            }
        })
        .collect();

    PrReviewSummary {
        target_label: target_label.to_string(),
        files_scanned: entries.len(),
        read_errors,
        passed,
        total_estimated_monthly_usd,
        budget_usd: budget_usd.filter(|b| b.is_finite() && *b >= 0.0),
        open_count,
        waived_count,
        expired_waivers_count,
        pillars,
        blocking_findings,
    }
}

/// Formats a [`PrReviewSummary`] into deterministic, redacted, `< 4 KiB` PR Markdown.
pub fn format_pr_comment_markdown(summary: &PrReviewSummary) -> String {
    let status = if summary.passed { "PASS" } else { "BLOCKED" };
    let budget_note = summary
        .budget_usd
        .filter(|b| b.is_finite() && *b >= 0.0)
        .map(|b| format!(" (budget: `${b:.2}/mo`)"))
        .unwrap_or_default();
    let est_usd = if summary.total_estimated_monthly_usd.is_finite()
        && summary.total_estimated_monthly_usd >= 0.0
    {
        summary.total_estimated_monthly_usd
    } else {
        0.0
    };

    let mut out = String::new();
    out.push_str(PR_COMMENT_MARKER);
    out.push('\n');
    out.push_str("## prompt2aws Architecture Review\n\n");
    out.push_str(&format!(
        "- **Target:** `{}` | **Files:** `{}` (errors: `{}`)\n",
        sanitize_markdown_cell(&summary.target_label, 80),
        summary.files_scanned,
        summary.read_errors
    ));
    out.push_str(&format!(
        "- **Status:** **{status}** | **est_monthly_usd:** `${est_usd:.2}/mo`{budget_note}\n"
    ));
    out.push_str(&format!(
        "- **Findings:** open=`{}` · waived=`{}` · expired_waivers=`{}`\n\n",
        summary.open_count, summary.waived_count, summary.expired_waivers_count
    ));
    out.push_str("| Pillar | Open | Crit/High | Waived | Status |\n");
    out.push_str("| :--- | :---: | :---: | :---: | :--- |\n");

    for pillar in PILLARS {
        let row = summary.pillars.iter().find(|p| p.pillar == pillar);
        let (open, crit_high, waived, p_status) = match row {
            Some(p) => (
                p.open_count,
                p.critical_high_open_count,
                p.waived_count,
                p.status.as_str(),
            ),
            None => (0, 0, 0, PillarSummaryStatus::Pass.as_str()),
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            pillar.display_name(),
            open,
            crit_high,
            waived,
            p_status
        ));
    }

    if summary.blocking_findings.is_empty() {
        out.push_str("\nNo open findings.\n");
    } else {
        out.push_str("\n### Top Blocking Findings\n\n");
        out.push_str("| File | Rule | Severity | Title |\n| :--- | :--- | :--- | :--- |\n");
        let mut included = 0usize;
        for finding in &summary.blocking_findings {
            let row = if finding.is_read_error {
                format!(
                    "| `{}` | `READ-ERROR` | `high` | {} |\n",
                    sanitize_markdown_cell(&finding.artifact_uri, 40),
                    sanitize_markdown_cell(&finding.title, 56),
                )
            } else {
                let rule_cell = match (&finding.authority_badge, &finding.aws_doc_url) {
                    (Some(badge), Some(url)) if url.starts_with("https://docs.aws.amazon.com/") => {
                        format!(
                            "`{}` ([{}]({}))",
                            sanitize_markdown_cell(&finding.rule_id, 28),
                            sanitize_markdown_cell(badge, 24),
                            url
                        )
                    }
                    (Some(badge), _) => format!(
                        "`{}` (`{}`)",
                        sanitize_markdown_cell(&finding.rule_id, 28),
                        sanitize_markdown_cell(badge, 24)
                    ),
                    _ => format!("`{}`", sanitize_markdown_cell(&finding.rule_id, 28)),
                };
                format!(
                    "| `{}` | {} | `{}` | {} |\n",
                    sanitize_markdown_cell(&finding.artifact_uri, 40),
                    rule_cell,
                    finding.severity.as_str(),
                    sanitize_markdown_cell(&finding.title, 56),
                )
            };
            if included >= MAX_BLOCKING_ROWS || out.len() + row.len() + 72 >= MAX_PR_COMMENT_BYTES {
                break;
            }
            out.push_str(&row);
            included += 1;
        }
        let omitted = summary.blocking_findings.len().saturating_sub(included);
        if omitted > 0 && out.len() + 64 < MAX_PR_COMMENT_BYTES {
            out.push_str(&format!("\n_Omitted {omitted} additional finding(s)._\n"));
        }
    }

    if out.len() >= MAX_PR_COMMENT_BYTES {
        let mut cut = MAX_PR_COMMENT_BYTES - 1;
        while cut > 0 && !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    out
}

/// Aggregates `entries` and renders deterministic, redacted `< 4 KiB` PR review Markdown.
pub fn render_pr_comment(
    entries: &[PrReviewEntry<'_>],
    target_label: &str,
    budget_usd: Option<f64>,
    passed: bool,
) -> String {
    let summary = aggregate_pr_review_summary(entries, target_label, budget_usd, passed);
    format_pr_comment_markdown(&summary)
}

/// Convenience helper rendering a `< 4 KiB` PR summary Markdown comment for a single review report.
pub fn render_single_review_pr_comment(
    report: &ArchitectureReviewReport,
    artifact_uri: &str,
    estimated_monthly_usd: Option<f64>,
    budget_usd: Option<f64>,
    passed: bool,
) -> String {
    let doc = PrReviewDocument {
        report,
        estimated_monthly_usd,
    };
    let entry = PrReviewEntry::ok(artifact_uri, doc);
    render_pr_comment(&[entry], artifact_uri, budget_usd, passed)
}
